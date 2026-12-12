//! The save folder the launcher shows and leaves alone (SAVE-HOME: on macOS the engine keeps a game's
//! save outside its build).

use super::services_tests::{built_game, read, tmp, write};
use super::{kept_saves, save_home};
use std::path::Path;

/// A `main.npdm` whose ACI0 names `id`.
fn npdm(id: u64) -> Vec<u8> {
    let mut npdm = vec![0u8; 0x100];
    npdm[..4].copy_from_slice(b"META");
    npdm[0x70..0x74].copy_from_slice(&0x80u32.to_le_bytes());
    npdm[0x80..0x84].copy_from_slice(b"ACI0");
    npdm[0x90..0x98].copy_from_slice(&id.to_le_bytes());
    npdm
}

/// Windows and Linux: the build's save folder, whatever else exists. macOS: the folder outside the
/// build once the engine made it, keyed by the title id in lower-case hex; the build's until then,
/// and for a build that names no title id.
#[test]
fn the_save_folder_is_outside_the_build_on_macos() {
    let (_t, dir) = tmp();
    let g = built_game(&dir);
    let root = format!("{dir}/data");
    let in_build = format!("{}/save", g.data_dir());
    // no title id: the build's, on every system
    assert_eq!(save_home::outside(&root, &g.data_dir()), None);
    assert_eq!(save_home::folder_in(&root, &g, true), in_build);
    write(
        &format!("{}/exefs/main.npdm", g.data_dir()),
        &npdm(0x0100_EA80_032E_A000),
    );
    let home = format!("{root}/games/0100ea80032ea000/save");
    assert_eq!(
        save_home::outside(&root, &g.data_dir()).as_deref(),
        Some(home.as_str())
    );
    // the engine has not made it yet (a build never started, or its save still inside the build)
    assert_eq!(save_home::folder_in(&root, &g, true), in_build);
    write(&format!("{home}/user1/slot.bin"), b"progress");
    assert_eq!(save_home::folder_in(&root, &g, true), home);
    assert_eq!(save_home::folder_in(&root, &g, false), in_build);
}

/// Deleting a build (Remove from library, ticked) keeps what is inside it and cannot reach a save the
/// engine keeps outside it: that folder is as it was, and a save still inside the build is kept in
/// `saves/<title id>` as before.
#[test]
fn deleting_a_build_leaves_the_save_outside_it() {
    let (_t, dir) = tmp();
    let g = built_game(&dir);
    write(
        &format!("{}/exefs/main.npdm", g.data_dir()),
        &npdm(0x0100_EA80_032E_A000),
    );
    let root = format!("{dir}/data");
    let home = save_home::outside(&root, &g.data_dir()).unwrap();
    write(&format!("{home}/user1/slot.bin"), b"progress");
    write(&format!("{}/save/user1/slot.bin", g.data_dir()), b"older");
    write(&format!("{}/sdmc/photo.jpg", g.data_dir()), b"jpg");
    let saves_root = format!("{root}/saves");
    let kept = kept_saves::keep(&g, &saves_root).unwrap().unwrap();
    kept_saves::delete_build(&g).unwrap();
    assert!(!Path::new(&g.build_dir).exists());
    assert_eq!(read(&format!("{home}/user1/slot.bin")), b"progress");
    assert_eq!(kept, format!("{saves_root}/0100ea80032ea000"));
    assert_eq!(read(&format!("{kept}/data/save/user1/slot.bin")), b"older");
    assert_eq!(read(&format!("{kept}/data/sdmc/photo.jpg")), b"jpg");
}
