use super::*;
use crate::services::{build_facts, save_home, sources};
use serde_json::json;
use std::fs;

#[test]
fn import_only_the_primary_and_keep_recovery_out_of_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mac = dir.join("Game.app/Contents/MacOS");
    let res = dir.join("Game.app/Contents/Resources");
    fs::create_dir_all(&mac).unwrap();
    let generation = "a".repeat(32);
    let mut rows = vec![];
    for (i, stem) in [(0_u64, "Game"), (2, "Game_p2")] {
        let id = 0x2000 + i;
        let data = res.join(format!("{stem}_data"));
        fs::create_dir_all(data.join("exefs")).unwrap();
        let mut meta = [0; 0x98];
        meta[..4].copy_from_slice(b"META");
        meta[0x70] = 0x80;
        meta[0x80..0x84].copy_from_slice(b"ACI0");
        meta[0x90..].copy_from_slice(&id.to_le_bytes());
        fs::write(data.join(e::NPDM), meta).unwrap();
        fs::write(data.join("generation"), &generation).unwrap();
        let lib = format!("{stem}{}", e::MODULE_SUFFIX);
        fs::write(mac.join(&lib), []).unwrap();
        fs::write(mac.join(stem), []).unwrap();
        rows.push(json!({"index":i,"id":format!("{id:016x}"),"loader":stem,
            "code":lib,"data":format!("{stem}_data"),"cache":format!("{stem}_build"),
            "saveOwner":"0000000000002000"}));
    }
    let manifest = json!({"format":1,"name":"Game","application":"0000000000002000",
        "generation":generation,"programs":rows});
    fs::write(res.join(e::PROGRAM_MANIFEST), manifest.to_string()).unwrap();
    let load = |name| sources::game_from_executable(mac.join(name).to_str().unwrap());
    let game = load("Game").unwrap();
    assert!(build_facts::has_build(&game));
    assert!(game.data_dir().ends_with("Contents/Resources/Game_data"));
    assert!(game.ini_path().ends_with("games/0000000000002000/Game.ini"));
    assert!(save_home::folder(&game).ends_with("games/0000000000002000/save"));
    assert!(load("Game_p2").is_err());
    assert!(kept_saves::delete_build(&game).is_err());
    fs::write(res.join("Game_p2_data/generation"), "wrong").unwrap();
    assert!(load("Game").is_err());
    assert!(mac.join("Game").is_file());
}
