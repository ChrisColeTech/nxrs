//! cfg: the config-savegame blocks and the region/model handshakes. 3dbrew `Config Services`
//! rev 25480. The block data is written into the caller's mapped buffer (the request's
//! translate pointer); a block this host does not hold is refused with a gap line. Config writes
//! and console-unique data are refused.

use crate::hle::{Host, Reply, Request, R_INVALID_CMD, R_OK};
use runtime3ds::Process3ds;

pub const GET_CONFIG_INFO_BLK2: u32 = 0x0001;
pub const SECURE_INFO_GET_REGION: u32 = 0x0002;
pub const GEN_HASH_CONSOLE_UNIQUE: u32 = 0x0003;
/// CFG:GetRegionCanadaUSA (0x00040000 -> result, u8): 1 when the region is USA and the country
/// Canada or the US
pub const GET_REGION_CANADA_USA: u32 = 0x0004;
pub const GET_SYSTEM_MODEL: u32 = 0x0005;
pub const GET_MODEL_NINTENDO_2DS: u32 = 0x0006;
pub const TRANSLATE_COUNTRY_INFO: u32 = 0x0008;
pub const GET_COUNTRY_CODE_STRING: u32 = 0x0009;
pub const GET_COUNTRY_CODE_ID: u32 = 0x000A;
pub const IS_FANGATE_SUPPORTED: u32 = 0x000B;
pub const GET_CONFIG_INFO_BLK8: u32 = 0x0401;
pub const SET_CONFIG_INFO_BLK4: u32 = 0x0402;
pub const UPDATE_CONFIG_NAND_SAVEGAME: u32 = 0x0403;
pub const GET_LOCAL_FRIEND_CODE_SEED_DATA: u32 = 0x0404;
pub const GET_LOCAL_FRIEND_CODE_SEED: u32 = 0x0405;
pub const SECURE_INFO_GET_REGION_S: u32 = 0x0406;
pub const SECURE_INFO_GET_BYTE101: u32 = 0x0407;
pub const SECURE_INFO_GET_SERIAL_NO: u32 = 0x0408;
pub const GET_LOCAL_FRIEND_CODE_SEED_DATA_I: u32 = 0x080F;
pub const SECURE_INFO_GET_REGION_I: u32 = 0x0816;

/// USA (3dbrew `CFG:SecureInfoGetRegion`: JPN 0, USA 1, EUR 2, ...)
pub const REGION: u8 = 1;
/// Old 3DS (3dbrew `CFG:GetSystemModel`)
pub const MODEL: u8 = 0;

/// USA's country code (3dbrew `Country Code List`)
pub const COUNTRY_USA: u8 = 49;
/// English (3dbrew `Config Savegame` block 0x000A0002)
pub const LANGUAGE_ENGLISH: u8 = 1;

/// this install's console unique ID (block 0x00090001): Azahar's format, a 32-bit random value in
/// the low word and 0x00010000 above it (`GenerateConsoleUniqueId`)
pub const CONSOLE_UNIQUE_ID: u64 = 0x0001_0000_4E58_5253;

/// CFG GenHashConsoleUnique (3dbrew 0x00030040, Azahar `cfg.cpp`): SHA-256 over the console
/// unique ID (8 bytes) and the 20-bit salt, the last 8 bytes of the digest as (low, high)
pub fn hash_console_unique(salt: u32) -> (u32, u32) {
    use sha2::Digest;
    let mut buffer = [0u8; 12];
    buffer[..8].copy_from_slice(&CONSOLE_UNIQUE_ID.to_le_bytes());
    buffer[8..].copy_from_slice(&(salt & 0x000F_FFFF).to_le_bytes());
    let digest = sha2::Sha256::digest(buffer);
    let word = |at: usize| u32::from_le_bytes(digest[at..at + 4].try_into().unwrap());
    (word(24), word(28))
}

/// one name per system language: 16 slots of 0x80 bytes (63 UTF-16LE units and a NUL), 0x800
/// bytes in all
fn names(name: &str) -> Vec<u8> {
    let mut bytes = vec![0u8; 16 * 0x80];
    for slot in 0..16 {
        for (i, unit) in name.encode_utf16().take(63).enumerate() {
            let at = slot * 0x80 + i * 2;
            bytes[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        }
    }
    bytes
}

/// a config-savegame block (3dbrew `Config Savegame`), as a fresh USA/English Old 3DS keeps it;
/// `None` for a block this host does not hold
pub fn block(block_id: u32) -> Option<Vec<u8>> {
    Some(match block_id {
        // user time offset (s64 ms): none
        0x0003_0001 => vec![0; 8],
        // backlight controls: power saving off, brightness 3
        0x0005_0001 => vec![0, 3],
        // stereo camera settings: 8 f32, the factory values (Azahar `cfg_defaults.cpp`
        // DEFAULT_STEREO_CAMERA_SETTINGS); stereoscopic titles read them for the 3D slider
        0x0005_0005 => [62.0f32, 289.0, 76.80000305175781, 46.08000183105469, 10.0, 5.0, 55.58000183105469, 21.56999969482422]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect(),
        // sound output mode: stereo
        0x0007_0001 => vec![1],
        // username: "NXRS" (UTF-16LE, 0x1C bytes incl. the NUL) + the ng-word version
        0x000A_0000 => {
            let mut bytes = vec![0u8; 0x1C];
            for (i, unit) in "NXRS".encode_utf16().enumerate() {
                bytes[i * 2..i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
            }
            bytes
        }
        // birthday: month, day
        0x000A_0001 => vec![1, 1],
        // language
        0x000A_0002 => vec![LANGUAGE_ENGLISH],
        // country info: byte 2 = state/province, byte 3 = country
        0x000B_0000 => vec![0, 0, 2, COUNTRY_USA],
        // country name: 16 UTF-16LE strings of 0x80 bytes, one per system language (3dbrew
        // `Config Savegame` 0x000B0001); the same name in every slot
        0x000B_0001 => names("United States"),
        // state/province name, the same layout (0x000B0002): province 2 of the USA, Washington DC
        // (Azahar `cfg_defaults.cpp` WASHINGTON_DC_STATE_ID)
        0x000B_0002 => names("Washington DC"),
        // the rest of Azahar's default set (`cfg_defaults.cpp` DEFAULT_CONFIG_BLOCKS), at its
        // sizes and values (3DS-MOON: Moon reads 0x000B0003 and threw when it was not held):
        // latitude/longitude (u32 0)
        0x000B_0003 => vec![0; 4],
        // New 3DS backlight controls (8 bytes, all off)
        0x0005_0009 => vec![0; 8],
        // console unique ID 1 (the same identity as ID 2) and ID 3 (a random u32: 0)
        0x0009_0000 => CONSOLE_UNIQUE_ID.to_le_bytes().to_vec(),
        0x0009_0002 => vec![0; 4],
        // parental restriction e-mail (0x200 bytes): none
        0x000C_0002 => vec![0; 0x200],
        // unknown 0x000E0000 (u8 0)
        0x000E_0000 => vec![0],
        // X-Device token (0x28 bytes): none
        0x000F_0006 => vec![0; 0x28],
        // system setup required flag (u32 1, Azahar's default)
        0x0011_0000 => vec![1, 0, 0, 0],
        // debug mode flag, clock sequence (u32 0 each)
        0x0013_0000 | 0x0015_0000 => vec![0; 4],
        // server type: "L1"
        0x0015_0002 => vec![b'L', b'1', 0, 0],
        // unknown 0x00160000, Miiverse access key (u32 0 each)
        0x0016_0000 | 0x0017_0000 => vec![0; 4],
        // parental controls: none set
        0x000C_0000 => vec![0; 0xC0],
        // COPPACS: none
        0x000C_0001 => vec![0; 0x14],
        // EULA agreed version: 1.0 (the version the SDK compares against)
        0x000D_0000 => vec![0, 0, 1, 0],
        // system model: Old 3DS
        0x000F_0004 => vec![MODEL, 0, 0, 0],
        // console unique ID 2 (3dbrew `Config Savegame` 0x00090001): this install's console
        // identity. A real console's is random per unit (Azahar generates one at first boot);
        // this host keeps one fixed value so per-console hashes stay stable across runs.
        0x0009_0001 => CONSOLE_UNIQUE_ID.to_le_bytes().to_vec(),
        _ => return None,
    })
}

pub fn command(host: &Host, process: &Process3ds, _tls: u32, request: &Request) -> Reply {
    match request.cmd {
        GET_CONFIG_INFO_BLK2 | GET_CONFIG_INFO_BLK8 => {
            // 3dbrew CFG:GetConfigInfoBlk2 (0x00010082): word 1 = size, word 2 = block id;
            // translate: a mapped-buffer descriptor (size << 4 | 0xC) and the output pointer
            let size = request.word(0) as usize;
            let block_id = request.word(1);
            let output = request.translated.get(1).copied().unwrap_or(0);
            let Some(mut bytes) = block(block_id) else {
                host.gap(format!("cfg: config block {block_id:#010x} ({size} bytes) is not held"));
                return Reply::err(crate::hle::R_INVALID);
            };
            bytes.resize(size.min(0x4000), 0);
            process.memory.write_bytes(output, &bytes);
            host.say(format!("cfg: block {block_id:#010x}, {size} bytes -> {output:#x}"));
            Reply::new(vec![R_OK, request.translated.first().copied().unwrap_or(0), output], 2)
        }
        GEN_HASH_CONSOLE_UNIQUE => {
            let (low, high) = hash_console_unique(request.word(0));
            host.say(format!("cfg: GenHashConsoleUnique salt {:#x}", request.word(0) & 0x000F_FFFF));
            Reply::new(vec![R_OK, low, high], 0)
        }
        SET_CONFIG_INFO_BLK4 | UPDATE_CONFIG_NAND_SAVEGAME => {
            host.gap(format!("cfg: command {:#06x} (config write) refused: the config is read-only headless", request.cmd));
            Reply::err(R_INVALID_CMD)
        }
        SECURE_INFO_GET_REGION | SECURE_INFO_GET_REGION_S | SECURE_INFO_GET_REGION_I => {
            Reply::new(vec![R_OK, REGION as u32], 0)
        }
        GET_REGION_CANADA_USA => {
            let canada_or_usa = REGION == 1 && matches!(COUNTRY_USA, 18 | 49);
            Reply::new(vec![R_OK, canada_or_usa as u32], 0)
        }
        GET_SYSTEM_MODEL => Reply::new(vec![R_OK, MODEL as u32], 0),
        // 3dbrew CFG:GetModelNintendo2DS: 0 = a 2DS, 1 = any other model
        GET_MODEL_NINTENDO_2DS => Reply::new(vec![R_OK, 1], 0),
        IS_FANGATE_SUPPORTED => Reply::new(vec![R_OK, 0], 0),
        TRANSLATE_COUNTRY_INFO | GET_COUNTRY_CODE_STRING | GET_COUNTRY_CODE_ID => {
            host.gap(format!("cfg: command {:#06x} (country-code table) not implemented", request.cmd));
            Reply::err(R_INVALID_CMD)
        }
        GET_LOCAL_FRIEND_CODE_SEED_DATA
        | GET_LOCAL_FRIEND_CODE_SEED_DATA_I
        | GET_LOCAL_FRIEND_CODE_SEED
        | SECURE_INFO_GET_BYTE101
        | SECURE_INFO_GET_SERIAL_NO => {
            host.gap(format!("cfg: command {:#06x} (console-unique data) refused", request.cmd));
            Reply::err(R_INVALID_CMD)
        }
        other => {
            host.gap(format!("cfg: command {other:#010x} not implemented"));
            Reply::err(R_INVALID_CMD)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3DS-W5b: the console-unique hash is SHA-256(console id LE ++ 20-bit salt LE), its last 8
    /// bytes; stable for a salt, the salt masked to 20 bits, different salts differ
    #[test]
    fn the_console_unique_hash_follows_the_salt() {
        use sha2::Digest;
        let mut buffer = [0u8; 12];
        buffer[..8].copy_from_slice(&CONSOLE_UNIQUE_ID.to_le_bytes());
        buffer[8..].copy_from_slice(&0x62300u32.to_le_bytes());
        let digest = sha2::Sha256::digest(buffer);
        let expected = (
            u32::from_le_bytes(digest[24..28].try_into().unwrap()),
            u32::from_le_bytes(digest[28..32].try_into().unwrap()),
        );
        assert_eq!(hash_console_unique(0x62300), expected);
        assert_eq!(hash_console_unique(0xFFF6_2300), expected, "the salt is 20 bits");
        assert_ne!(hash_console_unique(0x62301), expected);
        assert_eq!(block(0x0009_0001).unwrap().len(), 8);
    }

    /// 3DS-MOON: Moon reads the country name block (0x800 bytes); it was not held and the title
    /// threw a fatal err:f
    #[test]
    fn the_country_and_province_name_blocks_are_held() {
        let country = block(0x000B_0001).unwrap();
        assert_eq!(country.len(), 0x800);
        let slot = |bytes: &[u8], i: usize| {
            let units: Vec<u16> = bytes[i * 0x80..(i + 1) * 0x80]
                .chunks(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&u| u != 0)
                .collect();
            String::from_utf16(&units).unwrap()
        };
        assert_eq!(slot(&country, 0), "United States");
        assert_eq!(slot(&country, 15), "United States", "every language slot");
        let province = block(0x000B_0002).unwrap();
        assert_eq!((province.len(), slot(&province, 1)), (0x800, "Washington DC".to_owned()));
        // Azahar's default set, at its sizes
        for (id, size) in [
            (0x000B_0003, 4),
            (0x0005_0009, 8),
            (0x0009_0000, 8),
            (0x0009_0002, 4),
            (0x000C_0002, 0x200),
            (0x000E_0000, 1),
            (0x000F_0006, 0x28),
            (0x0011_0000, 4),
            (0x0013_0000, 4),
            (0x0015_0000, 4),
            (0x0015_0002, 4),
            (0x0016_0000, 4),
            (0x0017_0000, 4),
        ] {
            assert_eq!(block(id).map(|b| b.len()), Some(size), "block {id:#010x}");
        }
    }
}
