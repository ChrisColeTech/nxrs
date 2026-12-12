//! Builds the Objective-C shims on Apple targets: plain-Obj-C translation units behind C functions, linked into
//! `front`.
//!
//! macOS (docs/43 §4.4): `metal_layer.m` (`window_macos.rs` hands graphics the `CAMetalLayer` for the Metal surface)
//! and `menu.m` (the Frame Rate menu in the menu bar, `menu_macos.rs`), compiled with the macOS SDK.
//!
//! iOS (docs/47 P5): `ios_view.m` (the same `CAMetalLayer` functions over winit's `UIView`), `ios_pad.m` (the
//! on-screen pad and its menu) and `ios_app.m` (the audio session, the background, the thermal state), compiled
//! with the iphoneos or iphonesimulator SDK for the deployment target of the game's own objects (`IOS_MIN`, cc.rs).
//!
//! Other targets build nothing here (the shims and their FFI are compiled out).

use std::error::Error;
use std::process::Command;

/// The minimum iOS of the shims: the build tool's (`nxrs-build`'s `IOS_MIN`, src/cli/src/cc.rs).
const IOS_MIN: &str = "17.0";

fn main() -> Result<(), Box<dyn Error>> {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    // each `adapter/<name>.m` becomes `<name>.o` in the one archive
    let (shims, sdk, target, frameworks): (&[&str], &str, Option<String>, &[&str]) =
        match os.as_str() {
            "macos" => (
                &["metal_layer", "menu"],
                "macosx",
                None,
                &["AppKit", "Metal", "QuartzCore", "Foundation"],
            ),
            "ios" => {
                let sim = std::env::var("CARGO_CFG_TARGET_ABI").as_deref() == Ok("sim");
                (
                    &["ios_view", "ios_pad", "ios_app"],
                    if sim { "iphonesimulator" } else { "iphoneos" },
                    Some(format!(
                        "arm64-apple-ios{IOS_MIN}{}",
                        if sim { "-simulator" } else { "" }
                    )),
                    &[
                        "UIKit",
                        "Metal",
                        "QuartzCore",
                        "Foundation",
                        "GameController",
                        "AVFoundation",
                    ],
                )
            }
            _ => return Ok(()),
        };
    for name in shims {
        println!("cargo:rerun-if-changed=adapter/{name}.m");
    }
    println!("cargo:rerun-if-env-changed=NXRS_CC");

    let out = std::env::var("OUT_DIR")?;
    let archive = format!("{out}/libnxrs_front_adapter.a");
    std::fs::remove_file(&archive).ok();

    let mut objects = Vec::new();
    for name in shims {
        let source = format!("adapter/{name}.m");
        let object = format!("{out}/{name}.o");
        let mut cmd = match std::env::var("NXRS_CC") {
            Ok(cc) => Command::new(cc),
            Err(_) => {
                let mut c = Command::new("xcrun");
                c.arg("--sdk").arg(sdk).arg("clang");
                c
            }
        };
        if let Some(t) = &target {
            let sysroot = Command::new("xcrun")
                .args(["--sdk", sdk, "--show-sdk-path"])
                .output()?;
            cmd.arg("-target")
                .arg(t)
                .arg("-isysroot")
                .arg(String::from_utf8_lossy(&sysroot.stdout).trim());
        }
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
    for framework in frameworks {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    Ok(())
}
