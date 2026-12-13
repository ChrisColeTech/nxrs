//! Which linked build is running: the Mach-O UUID of the image that holds the engine, for the run log. A device
//! does not give an app's installed binary back; its log line can be compared with `dwarfdump --uuid` of the link.

const HEADER: usize = 32; // mach_header_64
const MAGIC_64: u32 = 0xfeed_facf;
const LC_UUID: u32 = 0x1b;

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// The LC_UUID of a thin 64-bit image (its header and load commands), as `dwarfdump --uuid` prints it.
fn parse(image: &[u8]) -> Option<String> {
    if word(image, 0)? != MAGIC_64 {
        return None;
    }
    let mut at = HEADER;
    for _ in 0..word(image, 16)? {
        let size = word(image, at + 4)? as usize;
        if size < 8 {
            return None;
        }
        if word(image, at)? == LC_UUID {
            let mut text = String::with_capacity(36);
            for (i, byte) in image.get(at + 8..at + 24)?.iter().enumerate() {
                if matches!(i, 4 | 6 | 8 | 10) {
                    text.push('-');
                }
                text.push_str(&format!("{byte:02X}"));
            }
            return Some(text);
        }
        at = at.checked_add(size)?;
    }
    None
}

/// The UUID of the image this code was linked into.
pub(crate) fn uuid() -> Option<String> {
    let mut info = std::mem::MaybeUninit::<libc::Dl_info>::uninit();
    // SAFETY: dladdr only looks the address up (this function's own) and fills `info` when it answers non-zero
    let base = unsafe {
        if libc::dladdr(uuid as *const () as *const libc::c_void, info.as_mut_ptr()) == 0 {
            return None;
        }
        info.assume_init().dli_fbase as *const u8
    };
    if base.is_null() {
        return None;
    }
    // SAFETY: the base of a loaded image is its mapped mach_header_64, followed by `sizeofcmds` (offset 20)
    // bytes of load commands
    let image = unsafe {
        let commands = base.add(20).cast::<u32>().read_unaligned() as usize;
        std::slice::from_raw_parts(base, HEADER + commands)
    };
    parse(image)
}

#[test]
fn uuid_is_this_executable_s_own() {
    let file = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let expected = parse(&file).expect("a test executable with an LC_UUID");
    assert_eq!(uuid(), Some(expected));
}

#[test]
fn parse_finds_the_command_and_rejects_damage() {
    let mut image = vec![0u8; HEADER];
    image[..4].copy_from_slice(&MAGIC_64.to_le_bytes());
    image[16..20].copy_from_slice(&2u32.to_le_bytes());
    image.extend([0x19u32, 8].iter().flat_map(|w| w.to_le_bytes()));
    image.extend([LC_UUID, 24].iter().flat_map(|w| w.to_le_bytes()));
    image.extend(0..16u8);
    assert_eq!(
        parse(&image).as_deref(),
        Some("00010203-0405-0607-0809-0A0B0C0D0E0F")
    );
    assert_eq!(parse(&image[..image.len() - 1]), None);
    image[HEADER + 4] = 0;
    assert_eq!(parse(&image), None);
    image[0] = 0;
    assert_eq!(parse(&image), None);
}
