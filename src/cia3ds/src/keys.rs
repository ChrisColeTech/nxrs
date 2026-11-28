//! The 3DS key set: the 64 key slots, the common keyYs, the 128-bit key
//! generator, and the parsers for the two key sources (`aes_keys.txt` and the
//! boot9 KeyX table).
//!
//! Key material never appears in an error message: every diagnostic names a
//! slot or a line, never a value. [`KeyBag`]'s `Debug` prints counts only.

use std::collections::BTreeMap;

use crate::builtin_keys::AES_KEYS_B64;
use crate::crypto::{self, CryptoError};

/// The public 128-bit generator constant, big-endian.
pub const GENERATOR_CONSTANT: [u8; 16] = [
    0x1F, 0xF9, 0xE9, 0xAA, 0xC5, 0xFE, 0x04, 0x08, 0x02, 0x45, 0x91, 0xDC, 0x5D, 0x52, 0x76, 0x8A,
];

/// The KeyX slot the ticket title key is generated from.
pub const TITLE_KEY_SLOT: u8 = 0x3D;

/// File offset of the retail 64 x 16-byte KeyX table in `boot9.bin`
/// (3dbrew `Bootloader`, boot9 image data: `0xffffd860` mapped at `0xffff0000`).
pub const BOOT9_KEY_X_TABLE_OFFSET: usize = 0xD860;

/// Size of the boot9 KeyX table (64 slots x 16 bytes).
pub const BOOT9_KEY_X_TABLE_SIZE: usize = 0x400;

/// Smallest boot9 image that holds the retail KeyX table.
pub const BOOT9_MIN_LEN: usize = BOOT9_KEY_X_TABLE_OFFSET + BOOT9_KEY_X_TABLE_SIZE;

/// A typed failure from key parsing or key use.
#[derive(Debug)]
pub enum KeyError {
    /// The compiled-in constant is not base64.
    InvalidBase64,
    /// The compiled-in constant does not decode to UTF-8.
    InvalidBuiltinText,
    /// A file with sections has no `:AES` section.
    NoAesSection,
    /// The `:AES` section holds no recognised key.
    NoKeysFound,
    /// A non-comment line has no `name=value` separator.
    MalformedLine { line: usize },
    /// A recognised key's value is not hexadecimal.
    InvalidHex { line: usize },
    /// A recognised key's value is not 32 hex characters (16 bytes).
    InvalidKeyLength { line: usize, length: usize },
    /// A KeyX slot the operation needs is absent.
    MissingKeyX { slot: u8 },
    /// A `commonN` KeyY the operation needs is absent.
    MissingCommonKeyY { index: u8 },
    /// The image is too small to hold the KeyX table.
    Boot9TooShort { len: usize, needed: usize },
    /// The encrypted ticket title key is not one AES block.
    InvalidTitleKeyLength { len: usize },
    /// The AES operation refused its input.
    Crypto(CryptoError),
}

impl std::fmt::Display for KeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidBase64 => {
                write!(f, "the built-in 3DS key set is not valid base64")
            }
            Self::InvalidBuiltinText => {
                write!(f, "the built-in 3DS key set does not decode to UTF-8 text")
            }
            Self::NoAesSection => write!(f, "the key file has no :AES section"),
            Self::NoKeysFound => write!(
                f,
                "the :AES section has no recognised keys (slot0x..KeyX/Y/N, common0..5, \
                 generatorConstant)"
            ),
            Self::MalformedLine { line } => {
                write!(f, "the key file line {line} is not `name=value`")
            }
            Self::InvalidHex { line } => {
                write!(
                    f,
                    "the key file line {line} has a value that is not hexadecimal"
                )
            }
            Self::InvalidKeyLength { line, length } => write!(
                f,
                "the key file line {line} has a {length}-character value; AES keys are 32"
            ),
            Self::MissingKeyX { slot } => {
                write!(f, "the 3DS key set has no KeyX for slot 0x{slot:02X}")
            }
            Self::MissingCommonKeyY { index } => {
                write!(f, "the 3DS key set has no common{index} KeyY")
            }
            Self::Boot9TooShort { len, needed } => write!(
                f,
                "the boot9 image is {len} bytes; the retail KeyX table ends at 0x{needed:X}"
            ),
            Self::InvalidTitleKeyLength { len } => write!(
                f,
                "the encrypted ticket title key is {len} bytes; it must be 16"
            ),
            Self::Crypto(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for KeyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Crypto(error) => Some(error),
            _ => None,
        }
    }
}

impl From<CryptoError> for KeyError {
    fn from(error: CryptoError) -> Self {
        Self::Crypto(error)
    }
}

/// The parsed 3DS key set: every known slot plus the common keyYs. Ordered by
/// slot/index so lookups and counts are deterministic.
#[derive(Clone)]
pub struct KeyBag {
    key_x: BTreeMap<u8, [u8; 16]>,
    key_y: BTreeMap<u8, [u8; 16]>,
    key_n: BTreeMap<u8, [u8; 16]>,
    common_key_y: BTreeMap<u8, [u8; 16]>,
    generator_constant: [u8; 16],
}

impl Default for KeyBag {
    fn default() -> Self {
        Self {
            key_x: BTreeMap::new(),
            key_y: BTreeMap::new(),
            key_n: BTreeMap::new(),
            common_key_y: BTreeMap::new(),
            generator_constant: GENERATOR_CONSTANT,
        }
    }
}

impl std::fmt::Debug for KeyBag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyBag")
            .field("key_x_slots", &self.key_x.len())
            .field("key_y_slots", &self.key_y.len())
            .field("key_n_slots", &self.key_n.len())
            .field("common_key_ys", &self.common_key_y.len())
            .finish_non_exhaustive()
    }
}

impl KeyBag {
    /// The built-in retail key set: decodes [`AES_KEYS_B64`], parses it, and
    /// requires the entries the decrypt path needs by name.
    pub fn builtin() -> Result<Self, KeyError> {
        use base64::Engine as _;
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(AES_KEYS_B64)
            .map_err(|_| KeyError::InvalidBase64)?;
        let text = std::str::from_utf8(&decoded).map_err(|_| KeyError::InvalidBuiltinText)?;
        let bag = parse_aes_keys(text)?;
        for slot in [0x2C, 0x25, TITLE_KEY_SLOT] {
            if bag.key_x(slot).is_none() {
                return Err(KeyError::MissingKeyX { slot });
            }
        }
        for index in 0..=5 {
            if bag.common_key_y_raw(index).is_none() {
                return Err(KeyError::MissingCommonKeyY { index });
            }
        }
        Ok(bag)
    }

    /// The KeyX for `slot`, if the set has it.
    pub fn key_x(&self, slot: u8) -> Option<&[u8; 16]> {
        self.key_x.get(&slot)
    }

    /// The KeyY for `slot`, if the set has it.
    pub fn key_y(&self, slot: u8) -> Option<&[u8; 16]> {
        self.key_y.get(&slot)
    }

    /// The KeyN for `slot`, if the set has it.
    pub fn key_n(&self, slot: u8) -> Option<&[u8; 16]> {
        self.key_n.get(&slot)
    }

    /// The `commonN` KeyY, if the set has it.
    pub fn common_key_y(&self, index: u8) -> Result<&[u8; 16], KeyError> {
        self.common_key_y_raw(index)
            .ok_or(KeyError::MissingCommonKeyY { index })
    }

    /// The generator constant this set uses.
    pub fn generator_constant(&self) -> &[u8; 16] {
        &self.generator_constant
    }

    /// Number of KeyX slots.
    pub fn key_x_count(&self) -> usize {
        self.key_x.len()
    }

    /// Number of KeyY slots.
    pub fn key_y_count(&self) -> usize {
        self.key_y.len()
    }

    /// Number of KeyN slots.
    pub fn key_n_count(&self) -> usize {
        self.key_n.len()
    }

    /// Number of common keyYs.
    pub fn common_key_y_count(&self) -> usize {
        self.common_key_y.len()
    }

    /// `keygen(KeyX[slot], key_y)`: the normal key for one slot.
    pub fn normal_key(&self, slot: u8, key_y: &[u8; 16]) -> Result<[u8; 16], KeyError> {
        let key_x = self
            .key_x
            .get(&slot)
            .ok_or(KeyError::MissingKeyX { slot })?;
        Ok(generate_key_with(key_x, key_y, &self.generator_constant))
    }

    /// Decrypts a ticket's title key with `keygen(KeyX 0x3D, common<index>)`
    /// and `IV = title_id` big-endian followed by 8 zero bytes.
    pub fn title_key_decrypt(
        &self,
        encrypted: &[u8],
        index: u8,
        title_id: u64,
    ) -> Result<Vec<u8>, KeyError> {
        if encrypted.len() != 16 {
            return Err(KeyError::InvalidTitleKeyLength {
                len: encrypted.len(),
            });
        }
        let common_key_y = *self.common_key_y(index)?;
        let key = self.normal_key(TITLE_KEY_SLOT, &common_key_y)?;
        let mut iv = [0u8; 16];
        iv[..8].copy_from_slice(&title_id.to_be_bytes());
        Ok(crypto::cbc_decrypt(&key, &iv, encrypted)?)
    }

    fn common_key_y_raw(&self, index: u8) -> Option<&[u8; 16]> {
        self.common_key_y.get(&index)
    }

    fn apply_entry(&mut self, key: &str, value: &str, line: usize) -> Result<bool, KeyError> {
        let key: String = key
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        if key == "generatorconstant" {
            self.generator_constant = decode_key(value, line)?;
            return Ok(true);
        }
        if let Some(rest) = key.strip_prefix("slot0x") {
            if rest.len() >= 3 {
                let (slot_text, kind) = rest.split_at(2);
                if let Ok(slot) = u8::from_str_radix(slot_text, 16) {
                    let target = match kind {
                        "keyx" => Some(&mut self.key_x),
                        "keyy" => Some(&mut self.key_y),
                        "keyn" => Some(&mut self.key_n),
                        _ => None,
                    };
                    if let Some(target) = target {
                        target.insert(slot, decode_key(value, line)?);
                        return Ok(true);
                    }
                }
            }
            return Ok(false);
        }
        if let Some(index_text) = key.strip_prefix("common") {
            match index_text.parse::<u8>() {
                Ok(index) if index <= 5 => {
                    self.common_key_y.insert(index, decode_key(value, line)?);
                    return Ok(true);
                }
                _ => {}
            }
        }
        Ok(false)
    }
}

/// Parses an `aes_keys.txt` file or a bare `:AES` block.
///
/// Lines outside the `:AES` section, `#` comments and blank lines are skipped;
/// `name=value` and `name: value` are both accepted, with whitespace ignored
/// inside a value. Unknown names are ignored so community files can carry
/// extra keys.
pub fn parse_aes_keys(text: &str) -> Result<KeyBag, KeyError> {
    let lines: Vec<&str> = text.lines().collect();
    let sectioned = lines.iter().any(|line| line.trim_start().starts_with(':'));
    let mut in_aes = !sectioned;
    let mut saw_aes_section = !sectioned;
    let mut recognised = 0usize;
    let mut bag = KeyBag::default();

    for (index, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(section) = line.strip_prefix(':') {
            in_aes = section.trim().eq_ignore_ascii_case("aes");
            saw_aes_section |= in_aes;
            continue;
        }
        if !in_aes {
            continue;
        }
        let Some((key, value)) = line.split_once('=').or_else(|| line.split_once(':')) else {
            return Err(KeyError::MalformedLine { line: index + 1 });
        };
        if bag.apply_entry(key, value, index + 1)? {
            recognised += 1;
        }
    }

    if !saw_aes_section {
        return Err(KeyError::NoAesSection);
    }
    if recognised == 0 {
        return Err(KeyError::NoKeysFound);
    }
    Ok(bag)
}

/// Parses the retail KeyX table out of a `boot9.bin` image.
///
/// The table is 64 x 16-byte KeyX values at [`BOOT9_KEY_X_TABLE_OFFSET`], slot
/// index = position. Only KeyX is present in boot9; the returned bag has no
/// keyYs and the default generator constant. The dev-unit table (file
/// `0xDC60`) is not selected here.
pub fn parse_boot9(image: &[u8]) -> Result<KeyBag, KeyError> {
    if image.len() < BOOT9_MIN_LEN {
        return Err(KeyError::Boot9TooShort {
            len: image.len(),
            needed: BOOT9_MIN_LEN,
        });
    }
    let mut bag = KeyBag::default();
    for slot in 0..=0x3Fu8 {
        let start = BOOT9_KEY_X_TABLE_OFFSET + usize::from(slot) * 16;
        let mut key = [0u8; 16];
        key.copy_from_slice(&image[start..start + 16]);
        bag.key_x.insert(slot, key);
    }
    Ok(bag)
}

/// `keygen(KeyX, KeyY)` with the public generator constant:
/// `ROR41( ((KeyX ROL 2) XOR KeyY) + CONSTANT )` over the 128-bit big-endian
/// values.
pub fn generate_key(key_x: &[u8; 16], key_y: &[u8; 16]) -> [u8; 16] {
    generate_key_with(key_x, key_y, &GENERATOR_CONSTANT)
}

fn generate_key_with(key_x: &[u8; 16], key_y: &[u8; 16], constant: &[u8; 16]) -> [u8; 16] {
    let rotated = rotate_left(key_x, 2);
    let mut mixed = [0u8; 16];
    for ((byte, rotated_byte), key_y_byte) in mixed.iter_mut().zip(rotated.iter()).zip(key_y.iter())
    {
        *byte = *rotated_byte ^ *key_y_byte;
    }
    let summed = add_be(&mixed, constant);
    rotate_right(&summed, 41)
}

fn decode_key(value: &str, line: usize) -> Result<[u8; 16], KeyError> {
    let compact: String = value
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    if compact.len() != 32 {
        return Err(KeyError::InvalidKeyLength {
            line,
            length: compact.len(),
        });
    }
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&compact[index * 2..index * 2 + 2], 16)
            .map_err(|_| KeyError::InvalidHex { line })?;
    }
    Ok(out)
}

fn rotate_left(value: &[u8; 16], bits: u32) -> [u8; 16] {
    let bits = bits % 128;
    if bits == 0 {
        return *value;
    }
    let byte_shift = (bits / 8) as usize;
    let bit_shift = bits % 8;
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        let high = value[(index + byte_shift) % 16];
        let circuit = value[(index + byte_shift + 1) % 16];
        *byte = if bit_shift == 0 {
            high
        } else {
            (high << bit_shift) | (circuit >> (8 - bit_shift))
        };
    }
    out
}

fn rotate_right(value: &[u8; 16], bits: u32) -> [u8; 16] {
    rotate_left(value, 128 - bits % 128)
}

fn add_be(left: &[u8; 16], right: &[u8; 16]) -> [u8; 16] {
    let mut out = [0u8; 16];
    let mut carry = 0u16;
    for index in (0..16).rev() {
        let sum = u16::from(left[index]) + u16::from(right[index]) + carry;
        out[index] = sum as u8;
        carry = sum >> 8;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex16(text: &str) -> [u8; 16] {
        let mut out = [0u8; 16];
        for (index, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
                .expect("test vector is hex");
        }
        out
    }

    fn to_hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    const SYNTHETIC_KEYS: &str = "\
: AES
# synthetic test data, not a real key file
generatorConstant=000102030405060708090a0b0c0d0e0f
slot0x2CKeyX=101112131415161718191a1b1c1d1e1f
slot0x2CKeyY=202122232425262728292a2b2c2d2e2f
slot0x3DKeyX=303132333435363738393a3b3c3d3e3f
common0=404142434445464748494a4b4c4d4e4f
:RSA
slot0x2CKeyX=ffffffffffffffffffffffffffffffff
";

    #[test]
    fn parse_aes_keys_reads_the_aes_section_only() {
        let bag = parse_aes_keys(SYNTHETIC_KEYS).expect("synthetic keys parse");
        assert_eq!(
            bag.key_x(0x2C),
            Some(&hex16("101112131415161718191a1b1c1d1e1f"))
        );
        assert_eq!(
            bag.key_y(0x2C),
            Some(&hex16("202122232425262728292a2b2c2d2e2f"))
        );
        assert_eq!(
            bag.key_x(0x3D),
            Some(&hex16("303132333435363738393a3b3c3d3e3f"))
        );
        assert_eq!(
            bag.common_key_y(0).expect("common0 present"),
            &hex16("404142434445464748494a4b4c4d4e4f")
        );
        assert_eq!(
            bag.generator_constant(),
            &hex16("000102030405060708090a0b0c0d0e0f")
        );
        assert_eq!(bag.key_x_count(), 2);
        assert_eq!(bag.key_y_count(), 1);
        assert_eq!(bag.key_n_count(), 0);
        assert_eq!(bag.common_key_y_count(), 1);
    }

    #[test]
    fn parse_aes_keys_accepts_colons_and_spaced_values() {
        let text = "\
:AES
slot0x25KeyX: 00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f
common1 = 10 11 12 13 14 15 16 17 18 19 1a 1b 1c 1d 1e 1f
";
        let bag = parse_aes_keys(text).expect("colon form parses");
        assert_eq!(
            bag.key_x(0x25),
            Some(&hex16("000102030405060708090a0b0c0d0e0f"))
        );
        assert_eq!(
            bag.common_key_y(1).expect("common1 present"),
            &hex16("101112131415161718191a1b1c1d1e1f")
        );
    }

    #[test]
    fn parse_aes_keys_names_structural_failures() {
        assert!(matches!(
            parse_aes_keys(":RSA\nname=00\n"),
            Err(KeyError::NoAesSection)
        ));
        assert!(matches!(
            parse_aes_keys(":AES\n# nothing here\n"),
            Err(KeyError::NoKeysFound)
        ));
        assert!(matches!(
            parse_aes_keys(":AES\ngarbage line\n"),
            Err(KeyError::MalformedLine { line: 2 })
        ));
        assert!(matches!(
            parse_aes_keys(":AES\nslot0x2CKeyX=not hex at all\n"),
            Err(KeyError::InvalidKeyLength { line: 2, .. })
        ));
        assert!(matches!(
            parse_aes_keys(":AES\nslot0x2CKeyX=00112233445566778899aabbccddeexx\n"),
            Err(KeyError::InvalidHex { line: 2 })
        ));
    }

    #[test]
    fn keygen_matches_the_pinned_vectors() {
        let bag = KeyBag::builtin().expect("builtin key set decodes");
        let key_y = hex16("27dca9c1f694db57d4748ce22bfc8f5a");
        let primary = bag.normal_key(0x2C, &key_y).expect("slot 0x2C present");
        assert_eq!(to_hex(&primary), "d8f641024f70f07452d235f989d5f9dd");
        let secondary = bag.normal_key(0x25, &key_y).expect("slot 0x25 present");
        assert_eq!(to_hex(&secondary), "a43f502d8f9e1eda8bfdc978fae14a76");
        println!("keygen slot 0x2C: {}", to_hex(&primary));
        println!("keygen slot 0x25: {}", to_hex(&secondary));
    }

    #[test]
    fn ticket_title_key_matches_the_pinned_vector() {
        let bag = KeyBag::builtin().expect("builtin key set decodes");
        let encrypted = hex16("52696b754b48332a2a52696b754b4833");
        let title_id = 0x0004_0000_0017_5E00u64;
        let title_key = bag
            .title_key_decrypt(&encrypted, 0, title_id)
            .expect("title key decrypts");
        assert_eq!(to_hex(&title_key), "d4016c1ecdd2ba5e2a2c6f88e9b3040e");
        println!(
            "ticket title key (common0, title id 0004000000175e00): {}",
            to_hex(&title_key)
        );
    }

    #[test]
    fn builtin_key_set_has_the_expected_entries() {
        let bag = KeyBag::builtin().expect("builtin key set decodes");
        assert_eq!(bag.key_x_count(), 32);
        assert_eq!(bag.key_y_count(), 16);
        assert_eq!(bag.key_n_count(), 50);
        assert_eq!(bag.common_key_y_count(), 6);
        assert_eq!(bag.generator_constant(), &GENERATOR_CONSTANT);
        for slot in [0x2C, 0x25, 0x3D] {
            assert!(bag.key_x(slot).is_some(), "KeyX slot 0x{slot:02X}");
        }
        for index in 0..=5 {
            assert!(bag.common_key_y_raw(index).is_some(), "common{index}");
        }
        println!(
            "builtin bag: {} KeyX, {} KeyY, {} KeyN, {} common",
            bag.key_x_count(),
            bag.key_y_count(),
            bag.key_n_count(),
            bag.common_key_y_count()
        );
    }

    #[test]
    fn missing_slot_errors_name_the_slot_without_values() {
        let bag = parse_aes_keys(":AES\ncommon0=404142434445464748494a4b4c4d4e4f\n")
            .expect("minimal bag parses");
        let error = bag
            .normal_key(0x2C, &[0u8; 16])
            .expect_err("slot 0x2C is absent");
        assert!(error.to_string().contains("0x2C"));
        assert!(matches!(error, KeyError::MissingKeyX { slot: 0x2C }));
        let error = bag.common_key_y(7).expect_err("common7 is absent");
        assert!(error.to_string().contains("common7"));
    }

    #[test]
    fn title_key_rejects_a_non_block_length() {
        let bag = KeyBag::builtin().expect("builtin key set decodes");
        let error = bag
            .title_key_decrypt(&[0u8; 17], 0, 0)
            .expect_err("17 bytes is not a title key");
        assert!(matches!(error, KeyError::InvalidTitleKeyLength { len: 17 }));
    }

    #[test]
    fn parse_boot9_reads_the_retail_table() {
        let mut image = vec![0u8; BOOT9_MIN_LEN];
        for slot in 0..=0x3Fu8 {
            let start = BOOT9_KEY_X_TABLE_OFFSET + usize::from(slot) * 16;
            image[start..start + 16].fill(slot);
        }
        let bag = parse_boot9(&image).expect("synthetic boot9 parses");
        assert_eq!(bag.key_x_count(), 64);
        assert_eq!(bag.key_x(0x00), Some(&[0x00u8; 16]));
        assert_eq!(bag.key_x(0x2C), Some(&[0x2Cu8; 16]));
        assert_eq!(bag.key_x(0x3F), Some(&[0x3Fu8; 16]));
        assert_eq!(bag.common_key_y_count(), 0);
        assert!(matches!(
            parse_boot9(&image[..0x100]),
            Err(KeyError::Boot9TooShort { .. })
        ));
        println!("boot9 synthetic image: 64 KeyX slots parsed");
    }
}
