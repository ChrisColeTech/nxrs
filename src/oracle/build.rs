//! nx-oracle32's dynarmic shim (src/a32.cpp, A32-W2), compiled against the dynarmic headers that the pinned
//! dynarmic-sys-mythrax 0.3.7 vendors (its static libraries, A32 and A64 frontends, link in through the crate).
//! The headers are found in cargo's registry, or where `DYNARMIC_VENDOR` points.

use std::path::PathBuf;

fn vendor() -> PathBuf {
    if let Some(dir) = std::env::var_os("DYNARMIC_VENDOR") {
        return dir.into();
    }
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from).unwrap_or_else(|| {
        let user = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).expect("a home folder");
        PathBuf::from(user).join(".cargo")
    });
    let registry = home.join("registry").join("src");
    for index in std::fs::read_dir(&registry).expect("cargo's registry sources").flatten() {
        let dir = index.path().join("dynarmic-sys-mythrax-0.3.7").join("vendor");
        if dir.join("dynarmic").join("interface").join("A32").join("a32.h").is_file() {
            return dir;
        }
    }
    panic!("dynarmic-sys-mythrax-0.3.7's vendor folder is not under {}; set DYNARMIC_VENDOR", registry.display());
}

fn main() {
    println!("cargo:rerun-if-changed=src/a32.cpp");
    println!("cargo:rerun-if-env-changed=DYNARMIC_VENDOR");
    cc::Build::new()
        .cpp(true)
        .file("src/a32.cpp")
        .include(vendor())
        .flag_if_supported("/std:c++20")
        .flag_if_supported("-std=c++20")
        .flag_if_supported("/EHsc")
        .flag_if_supported("/permissive-")
        .compile("a32shim");
}
