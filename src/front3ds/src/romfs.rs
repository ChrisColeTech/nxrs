//! the reader behind the SDK's SelfNCCH RomFS file (the dump's IVFC level-3 image): the dump
//! itself when it is plaintext, else cia3ds' decrypt-on-read source with the built-in key set
//! (docs/37 §4). A `.cia` always takes the second path (its container is not an NCSD/NCCH, and a
//! retail CIA's NCCH is encrypted).

use os3ds::hle::{FileImage, ImageReader};
use std::path::Path;
use std::sync::Arc;
use translator3ds::cia3ds::{DecryptingSource, KeyBag, MAX_READ};

/// plaintext reads through a decrypting source, split at its read limit
struct Decrypting(DecryptingSource);

impl ImageReader for Decrypting {
    fn read_at(&self, offset: u64, out: &mut [u8]) -> bool {
        let mut done = 0usize;
        while done < out.len() {
            let len = (out.len() - done).min(MAX_READ as usize);
            match self.0.read_at(offset + done as u64, len as u64) {
                Ok(bytes) if bytes.len() == len => out[done..done + len].copy_from_slice(&bytes),
                _ => return false,
            }
            done += len;
        }
        true
    }
}

/// the image's reader, level-3 offset and size, and how it is read (for the log)
pub fn romfs_image(dump: &Path) -> Result<(Arc<dyn ImageReader>, u64, u64, &'static str), String> {
    if let Some((base, size)) = os3ds::launch::romfs_image_range(dump) {
        return Ok((Arc::new(FileImage(dump.to_path_buf())), base, size, "plaintext"));
    }
    let keys = KeyBag::builtin().map_err(|e| e.to_string())?;
    let source = DecryptingSource::open(dump, &keys).map_err(|e| e.to_string())?;
    let ncch = source.content0_offset();
    let reader = Decrypting(source);
    let (base, size) = os3ds::launch::romfs_range_at(&reader, ncch)
        .ok_or_else(|| "no IVFC RomFS in the decrypted content".to_owned())?;
    Ok((Arc::new(reader), base, size, "decrypted on read, built-in keys"))
}
