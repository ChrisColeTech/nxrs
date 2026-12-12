//! The read-back of a game folder's copy to the Games drive: two files are the same only when
//! every byte is; a copy that differs anywhere, is shorter or longer, or cannot be read, is not.
//! (A drive took a 3 GB folder without an error and handed back other bytes in 1,454 files of it,
//! 2026-12-12: the copy is compared with its source before the folder that was there is touched.)

mod common;

use common::*;
use nxrs_launcher::services::ios_folders::{Step, copy_to_drive, same_bytes};

#[test]
fn a_copy_is_the_same_only_byte_for_byte() {
    let (_t, dir) = tmp();
    let file = |name: &str| format!("{dir}/{name}");
    // longer than one block of the comparison, so a difference in a later block is met
    let mut bytes = vec![7u8; (1 << 20) + 4096];
    write(&file("a"), &bytes);
    write(&file("same"), &bytes);
    assert!(same_bytes(&file("a"), &file("same")));
    let last = bytes.len() - 1;
    bytes[last] = 8;
    write(&file("last"), &bytes);
    assert!(!same_bytes(&file("a"), &file("last")), "the last byte");
    bytes.truncate(last);
    write(&file("short"), &bytes);
    assert!(!same_bytes(&file("a"), &file("short")), "one byte short");
    assert!(!same_bytes(&file("a"), &file("missing")));
    write(&file("empty"), b"");
    write(&file("empty2"), b"");
    assert!(same_bytes(&file("empty"), &file("empty2")));
}

#[test]
fn a_good_copy_says_it_was_read_back_and_leaves_nothing_aside() {
    let (_t, dir) = tmp();
    let (folder, drive) = (format!("{dir}/Kart.nxrsgame"), format!("{dir}/drive"));
    write(&format!("{folder}/game.json"), b"{}");
    write(&format!("{folder}/code/engine.dylib"), b"engine");
    write(&format!("{drive}/Kart.nxrsgame/old.txt"), b"before");
    let said = std::cell::RefCell::new(Vec::new());
    let say = |step: Step| {
        if let Step::Line(line) = step {
            said.borrow_mut().push(line);
        }
    };
    let there = copy_to_drive(&folder, &drive, "", &say).unwrap();
    assert_eq!(read(&format!("{there}/code/engine.dylib")), "engine");
    assert!(
        said.borrow()
            .iter()
            .any(|l| l.contains("Reading the copy back"))
    );
    let left: Vec<String> = std::fs::read_dir(&drive)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["Kart.nxrsgame"], "no .part and no .old");
    assert!(!std::path::Path::new(&format!("{there}/old.txt")).exists());
}
