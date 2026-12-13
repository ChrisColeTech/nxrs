//! Exercise the shipped command with an extracted synthetic title and no toolchain.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(bytes: &mut [u8], at: usize, word: u32) {
    bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
}

fn nso(bss: u32) -> Vec<u8> {
    let mut f = vec![0; 0xd00];
    f[..4].copy_from_slice(b"NSO0");
    // A header the native writer normalizes even with uncompressed segments.
    put(&mut f, 12, translator::loader::zbic::NSO_FLAG_ZBIC);
    for i in 0..3 {
        let base = i as u32 * 0x400;
        put(&mut f, 0x10 + i * 16, 0x100 + base);
        put(&mut f, 0x14 + i * 16, base);
        put(&mut f, 0x18 + i * 16, 0x400);
        put(&mut f, 0x60 + i * 4, 0x400);
    }
    put(&mut f, 0x3c, bss);
    put(&mut f, 0x100, 0xe12fff1e); // bx lr
    put(&mut f, 0x104, 0x10);
    f[0x110..0x114].copy_from_slice(b"MOD0");
    put(&mut f, 0x114, 0x3f0);
    for (i, word) in [5, 0x500, 6, 0x600, 11, 16, 0, 0].into_iter().enumerate() {
        put(&mut f, 0x500 + i * 4, word);
    }
    f
}

fn fixture(tag: &str) -> Fixture {
    let root = std::env::temp_dir().join(format!("nxrs-portable-{tag}-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let f = Fixture(root);
    let game = f.0.join("dump");
    fs::create_dir_all(game.join("exefs")).unwrap();
    fs::create_dir_all(game.join("romfs/maps")).unwrap();
    fs::write(game.join("romfs/maps/level one"), b"map").unwrap();
    let mut npdm = vec![0; 0x100];
    npdm[..4].copy_from_slice(b"META");
    put(&mut npdm, 0x70, 0x80);
    npdm[0x80..0x84].copy_from_slice(b"ACI0");
    npdm[0x90..0x98].copy_from_slice(&0x0100_1234_5678_9000u64.to_le_bytes());
    fs::write(game.join("exefs/main.npdm"), npdm).unwrap();
    for name in ["sdk", "main", "subsdk2", "rtld"] {
        let bss = if name == "main" { 0x200000 } else { 0 };
        fs::write(game.join("exefs").join(name), nso(bss)).unwrap();
    }
    let mut nacp = vec![0; 0x4000];
    nacp[..5].copy_from_slice(b"Title");
    nacp[0x3060..0x3065].copy_from_slice(b"1.2.3");
    fs::write(game.join("control.nacp"), nacp).unwrap();
    fs::write(game.join("icon_AmericanEnglish.dat"), b"cover").unwrap();
    f
}

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nxrs-build"))
        .env("PATH", root.join("no-tools"))
        .env("NXRS_CLANG", "missing-compiler")
        .env("NXRS_IOS_BUNDLE_PREFIX", "bad prefix")
        .env_remove("NXRS_PROGRAM_INDEX")
        .current_dir(root)
        .args(["build", "dump", "-o", "Demo", "--machine"])
        .args(args)
        .output()
        .unwrap()
}

const PORTABLE: &[&str] = &["--target", "ios", "--ios-layout", "portable"];

fn inventory(root: &Path, dir: &Path, rows: &mut Vec<String>) -> (usize, u64) {
    let (mut n, mut bytes) = (0, 0);
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let name = p.strip_prefix(root).unwrap().to_str().unwrap().replace('\\', "/");
        if p.is_dir() {
            let (k, b) = inventory(root, &p, rows);
            n += k;
            bytes += b;
        } else if name != "checksums.sha256" {
            let content = fs::read(&p).unwrap();
            if name.starts_with("data/") {
                n += 1;
                bytes += content.len() as u64;
            }
            assert!(!name.ends_with(".dylib") && !name.ends_with(".o") && !name.ends_with(".c"));
            rows.push(format!("{:x}  ./{name}\n", Sha256::digest(&content)));
        }
    }
    (n, bytes)
}

#[test]
fn command_exports_the_original_program_assets_and_every_hash_without_tools() {
    let f = fixture("ok");
    let shaders = f.0.join("native/shaders");
    fs::create_dir_all(shaders.join("spv")).unwrap();
    fs::write(shaders.join("manifest.tsv"), "00000000000000aa\tps\tps\tmaxwell\tok\t4\tlive\n").unwrap();
    fs::write(shaders.join("spv/00000000000000aa.spv"), b"test").unwrap();
    fs::write(shaders.join("spv/00000000000000aa.json"), b"{}").unwrap();
    let result = run(&f.0, &[PORTABLE, &["--shaders-from", "native"]].concat());
    assert!(result.status.success(), "{result:?}");
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(stdout.contains("@result\tok\t") && stdout.trim_end().ends_with("Demo.nxrsgame"));
    assert!(!stdout.contains("Compiling") && !stdout.contains("ARM32 to C"));
    let dir = f.0.join("nxrs-ios-portable/Demo");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    let build: Value = serde_json::from_slice(&fs::read(dir.join("build.json")).unwrap()).unwrap();
    assert_eq!(build["layout"], "portable");
    assert!(build.get("signature").is_none());
    let root = dir.join("Demo.nxrsgame");
    let read = |path: &str| fs::read(root.join(path)).unwrap();
    let v: Value = serde_json::from_slice(&read("game.json")).unwrap();
    assert_eq!(v["format"], 2);
    assert_eq!(v["interface"], 2);
    assert_eq!(v["platform"], "ios");
    assert_eq!(v["arch"], "a32");
    assert_eq!(v["titleId"], "0100123456789000");
    assert_eq!(v["name"], "Demo");
    assert_eq!(v["title"], "Title");
    assert_eq!(v["version"], "1.2.3");
    assert_eq!(v["artwork"]["cover"], "cover.jpg");
    assert_eq!(v["programVersion"], 1);
    assert_eq!(v["entry"], "program/a32.tsv");
    assert_eq!(v["requiredFeatures"], json!(["a32-nso"]));
    assert!(v.get("code").is_none() && v.get("signing").is_none());
    assert!(!root.join("code").exists() && !root.join("data/a32.tsv").exists());
    assert_eq!(read("program/a32.tsv"), b"main\t0x200000\nsubsdk2\t0x600000\nsdk\t0x800000\n");
    assert_eq!(read("data/exefs/main"), nso(0x200000));
    assert_eq!(read("data/exefs/sdk"), nso(0));
    assert_eq!(read("cover.jpg"), b"cover");
    assert_eq!(read("data/romfs/maps/level one"), b"map");
    assert_eq!(read("data/shaders/spv/00000000000000aa.spv"), b"test");
    assert!(!read("legal/MoltenVK.txt").is_empty());
    let mut rows = vec![];
    let (files, bytes) = inventory(&root, &root, &mut rows);
    rows.sort_by(|a, b| a[66..].cmp(&b[66..]));
    assert_eq!(v["data"], json!({"path":"data","files":files,"bytes":bytes}));
    assert!(!rows.is_empty());
    assert_eq!(read("checksums.sha256"), rows.concat().as_bytes());
    assert!(!run(&f.0, PORTABLE).status.success());
    assert_eq!(read("checksums.sha256"), rows.concat().as_bytes());
}

#[test]
fn incompatible_options_are_usage_errors_before_opening_input() {
    let f = fixture("options");
    fs::remove_dir_all(f.0.join("dump")).unwrap();
    for args in [
        vec!["--ios-layout", "portable"],
        vec!["--ios-layout", "portable", "--target", "web"],
        vec!["--ios-layout", "portable", "--target", "ios-sim"],
        vec!["--ios-layout", "portable", "--target", "ios", "--sign", "abcd"],
        vec!["--ios-layout", "portable", "--target", "ios", "--no-build"],
        vec!["--ios-layout", "app", "--portable-dlc", "extra.nsp"],
        vec!["--ios-layout", "folder", "--target", "ios"],
    ] {
        let result = run(&f.0, &args);
        assert_eq!(result.status.code(), Some(2), "{result:?}");
    }
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 0);
}

#[test]
fn explicit_output_preserves_native_folders_and_refuses_incomplete_assets() {
    let f = fixture("configured");
    let args = [PORTABLE, &["--outdir", "chosen", "--sign", "none"]].concat();
    let folder = f.0.join("chosen/Demo.nxrsgame");
    let native = folder.join("code/engine.dylib");
    fs::create_dir_all(native.parent().unwrap()).unwrap();
    fs::write(&native, b"native").unwrap();
    assert!(!run(&f.0, &args).status.success());
    assert_eq!(fs::read(native).unwrap(), b"native");
    fs::remove_dir_all(&folder).unwrap();
    for extra in [
        vec!["--shaders-from", "missing"],
        vec!["--portable-dlc", "missing.nsp", "--keys", "missing.keys"],
    ] {
        let r = run(&f.0, &[args.as_slice(), &extra].concat());
        assert_eq!(r.status.code(), Some(1), "{r:?}");
        assert!(!folder.exists());
    }
    let r = run(&f.0, &args);
    assert!(r.status.success(), "{r:?}");
    assert!(folder.join("checksums.sha256").is_file());
    assert!(!f.0.join("nxrs-ios-portable").exists());
}

#[test]
fn damaged_or_incompatible_inputs_do_not_publish_a_game() {
    let f = fixture("bad");
    let bad = |why: &str| {
        let r = run(&f.0, PORTABLE);
        assert_eq!(r.status.code(), Some(1), "{r:?}");
        assert!(String::from_utf8_lossy(&r.stderr).contains(why), "{r:?}");
        assert!(!f.0.join("nxrs-ios-portable/Demo/Demo.nxrsgame").exists());
    };
    let game = f.0.join("dump");
    let asset = game.join("romfs/hidden");
    fs::write(&asset, [0xcf, 0xfa, 0xed, 0xfe]).unwrap();
    bad("Native code");
    fs::remove_file(asset).unwrap();
    let sdk = game.join("exefs/sdk");
    fs::write(&sdk, b"NSO0").unwrap();
    bad("sdk");
    let mut module = nso(0);
    put(&mut module, 0x34, u32::MAX);
    fs::write(&sdk, module).unwrap();
    bad("invalid A32 image size");
    fs::write(&sdk, nso(0)).unwrap();
    let path = game.join("exefs/main.npdm");
    let mut npdm = fs::read(&path).unwrap();
    npdm[0x90..0x98].fill(0);
    fs::write(&path, &npdm).unwrap();
    bad("stable title ID");
    npdm[12] = 1;
    fs::write(path, npdm).unwrap();
    bad("64-bit");
}
