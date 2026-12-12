//! Builds the AppKit shims on macOS (docs/43 §4.4): plain-Obj-C translation units behind C functions,
//! linked into `front` — `metal_layer.m` (`window_macos.rs` hands graphics the `CAMetalLayer` for the Metal
//! surface) and `menu.m` (the Frame Rate menu in the menu bar, `menu_macos.rs`). Non-macOS targets build
//! nothing here (the shims and their FFI are compiled out).

use std::error::Error;
use std::process::Command;

/// The shims: each `adapter/<name>.m` becomes `<name>.o` in the one archive.
const SHIMS: &[&str] = &["metal_layer", "menu"];

fn main() -> Result<(), Box<dyn Error>> {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return Ok(());
    }
    for name in SHIMS {
        println!("cargo:rerun-if-changed=adapter/{name}.m");
    }
    println!("cargo:rerun-if-env-changed=NXRS_CC");

    let out = std::env::var("OUT_DIR")?;
    let archive = format!("{out}/libnxrs_front_adapter.a");
    std::fs::remove_file(&archive).ok();

    let mut objects = Vec::new();
    for name in SHIMS {
        let source = format!("adapter/{name}.m");
        let object = format!("{out}/{name}.o");
        let mut cmd = match std::env::var("NXRS_CC") {
            Ok(cc) => Command::new(cc),
            Err(_) => {
                let mut c = Command::new("xcrun");
                c.arg("--sdk").arg("macosx").arg("clang");
                c
            }
        };
        // No ARC needed (the shims use __bridge casts and manual pointer discipline), but the frameworks matter.
        let status = cmd
            .args(["-O2", "-fobjc-arc", "-c", &source])
            .arg("-o")
            .arg(&object)
            .status()?;
        if !status.success() {
            return Err(format!("compiling {source} failed: {status}").into());
        }
        objects.push(object);
    }
    let status = Command::new("ar")
        .arg("rcs")
        .arg(&archive)
        .args(&objects)
        .status()?;
    if !status.success() {
        return Err(format!("archiving {archive} failed: {status}").into());
    }

    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-link-lib=static=nxrs_front_adapter");
    for framework in ["AppKit", "Metal", "QuartzCore", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    Ok(())
}
