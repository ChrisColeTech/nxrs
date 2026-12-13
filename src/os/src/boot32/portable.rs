//! Read the original NSOs directly. Validate the allocation and segment ranges
//! before passing any compressed data to the native boot's NSO reader.
use super::Layout;
use nxrt::a32::layout;
use std::{io::Read, path::Path};

pub(super) fn read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let io = |e| format!("{}: {e}", path.display());
    let meta = path.symlink_metadata().map_err(io)?;
    if !meta.is_file() || meta.len() > limit {
        return Err(format!("invalid portable file {}", path.display()));
    }
    let mut bytes = vec![];
    std::fs::File::open(path)
        .map_err(io)?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() as u64 != meta.len() {
        return Err(format!("{} changed during read", path.display()));
    }
    Ok(bytes)
}

fn rows(table: &str, legacy: bool) -> Result<Vec<(&str, u32)>, String> {
    let order = layout::order();
    let mut names = order.iter();
    let mut rows = vec![];
    if !table.ends_with('\n') || table.contains('\r') {
        return Err("expected LF-terminated a32.tsv".into());
    }
    for line in table.lines() {
        let f: Vec<_> = line.split('\t').collect();
        let (name, hex) = match f[..] {
            [n, b] if !legacy => (n, b),
            [n, b, _] if legacy => (n, b),
            _ => return Err("wrong number of columns in a32.tsv".into()),
        };
        if !names.any(|n| n == name) {
            return Err(format!("invalid module or order: {name}"));
        }
        let base = hex
            .strip_prefix("0x")
            .filter(|s| !s.is_empty() && s.len() <= 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|s| u32::from_str_radix(s, 16).ok())
            .ok_or("invalid a32.tsv base")?;
        rows.push((name, base));
    }
    if !matches!(rows.first(), Some(("main", _))) {
        return Err("missing main".into());
    }
    Ok(rows)
}

fn size(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 256 || &bytes[..4] != b"NSO0" {
        return None;
    }
    let field = |i: usize| u32::from_le_bytes(std::array::from_fn(|j| bytes[i + j])) as u64;
    let mut end = 0;
    for i in 1..=3 {
        let start = field(i * 16 + 4);
        let len = field(i * 16 + 8);
        if start < end || start & 4095 != 0 || (i == 1 && (start != 0 || len == 0)) {
            return None;
        }
        end = start + len;
    }
    Some(end + field(0x3c))
}

pub(super) fn files(l: &Layout, legacy: bool) -> Result<Vec<(String, u32, Vec<u8>)>, String> {
    let table = String::from_utf8(read(&l.table, 4096)?).map_err(|e| e.to_string())?;
    let mut files = vec![];
    let mut expected = layout::a32::CODE_BASE;
    let mut remaining = 512 << 20;
    for (name, base) in rows(&table, legacy)? {
        if base as u64 != expected {
            return Err(format!("{name}: expected base {expected:#x}"));
        }
        let bytes = read(&l.exefs.join(name), remaining)?;
        remaining -= bytes.len() as u64;
        let len = size(&bytes).ok_or_else(|| format!("invalid NSO segments: {name}"))?;
        expected = nxrt::mem::align_up(expected + len, layout::ALIGN);
        if expected > layout::a32::CODE_END {
            return Err(format!("{name}: image outside code region"));
        }
        files.push((name.to_string(), base, bytes));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_size_checks_segment_order_and_counts_bss_without_wrapping() {
        let mut header = [0; 256];
        header[..4].copy_from_slice(b"NSO0");
        assert_eq!(size(&header), None);
        for (at, value) in [
            (0x18, 4u32),
            (0x24, 4096),
            (0x28, 12),
            (0x34, 8192),
            (0x38, 8),
            (0x3c, u32::MAX),
        ] {
            header[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        assert_eq!(size(&header), Some(8200 + u32::MAX as u64));
        assert_eq!(size(&header[..255]), None);
        header[0x35] = 16;
        assert_eq!(size(&header), None);
        header[0x35] = 32;
        header[0x24] = 1;
        assert_eq!(size(&header), None);
    }

    #[test]
    fn strict_rows_and_explicit_legacy() {
        let table = "main\t0x200000\nsdk\t0x1000000\n";
        assert_eq!(rows(table, false).unwrap()[1], ("sdk", 0x1000000));
        let legacy = "main\t0x200000\t./main.dylib\n";
        assert!(rows(legacy, false).is_err());
        assert_eq!(rows(legacy, true).unwrap(), vec![("main", 0x200000)]);
        for bad in [
            "../main\t0x0\n",
            "main\t123\n",
            "main\t0x1",
            "main\t0x1\nmain\t0x2\n",
            "sdk\t0x0\n",
        ] {
            assert!(rows(bad, false).is_err());
        }
    }
}
