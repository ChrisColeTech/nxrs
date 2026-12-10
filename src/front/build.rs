//! Builds the AppKit metal-layer shim on macOS (docs/43 §4.4): one plain-Obj-C translation unit behind a
//! C header, linked into `front` so `window_macos.rs` hands graphics the `CAMetalLayer` for the Metal
//! surface. Non-macOS targets build nothing here (the shim and its FFI are compiled out).

use std::error::Error;
use std::process::Command;

fn main() -> Result<(), Box<dyn Error>> {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return Ok(());
    }
    println!("cargo:rerun-if-changed=adapter/metal_layer.m");
    println!("cargo:rerun-if-env-changed=NXRS_CC");

    let out = std::env::var("OUT_DIR")?;
    let object = format!("{out}/metal_layer.o");
    let archive = format!("{out}/libnxrs_front_adapter.a");
    std::fs::remove_file(&archive).ok();

    let mut cmd = match std::env::var("NXRS_CC") {
        Ok(cc) => Command::new(cc),
        Err(_) => {
            let mut c = Command::new("xcrun");
            c.arg("--sdk").arg("macosx").arg("clang");
            c
        }
    };
    // No ARC needed (the shim uses __bridge casts and manual pointer discipline), but the frameworks matter.
    let status = cmd
        .args(["-O2", "-fobjc-arc", "-c", "adapter/metal_layer.m"])
        .arg("-o")
        .arg(&object)
        .status()?;
    if !status.success() {
        return Err(format!("compiling adapter/metal_layer.m failed: {status}").into());
    }
    let status = Command::new("ar")
        .arg("rcs")
        .arg(&archive)
        .arg(&object)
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