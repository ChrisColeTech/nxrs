//! Links the codec libraries into nxos.
//!
//! Windows: third_party/ (libopus, libvpx's VP8 and VP9 decoders, dav1d; static x86_64 archives built from source with
//! MinGW-w64; provenance and licenses in the README's "Credits and licenses"). rustc bundles them into the staticlib;
//! the game's link adds legacy_stdio_definitions.
//!
//! Linux: those archives are PE objects, so the system's libopus, libvpx and libdav1d are linked instead (the same
//! upstream libraries; pkg-config), and src/media/ffdec.c, the H.264 / AAC decoder over FFmpeg's libavcodec (what Media
//! Foundation does on Windows), is compiled against the system headers. All of them are linked dynamically: the game
//! link adds `-lopus -lvpx -ldav1d -lavcodec -lavutil`.
//!
//! Linux release: `NXRS_CODECS=<prefix>` names static, position-independent builds of the same libraries
//! (scripts/build/linux-deps.sh: `<prefix>/lib/*.a`, `<prefix>/include`). They are linked `static=`, so rustc bundles
//! them into the engine's staticlib and a game needs none of them installed (nxrs-build, built in the same cargo run,
//! then links only ALSA: cc.rs `STATIC_CODECS`).
//!
//! macOS (arm64): third_party/{opus,vpx,dav1d}/macos-arm64/, static archives of the same versions built for macOS 12.0
//! by scripts/build/macos-deps.sh (third_party/MACOS-ARCHIVES.md: flags, sizes, SHA-256). rustc bundles them into the
//! staticlib as on Windows; a game's link names no codec library. H.264 / AAC are VideoToolbox's (media/macos.rs).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        linux();
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        apple("macos-arm64", "scripts/build/macos-deps.sh codecs");
        gc_shim();
        return;
    }
    // iOS (docs/47 P4): the same three archives built for a device (`ios-arm64`) and for the simulator
    // (`ios-arm64-sim`, the target's ABI is "sim") by scripts/build/ios-deps.sh (third_party/IOS-ARCHIVES.md)
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        let sim = std::env::var("CARGO_CFG_TARGET_ABI").as_deref() == Ok("sim");
        apple(
            if sim { "ios-arm64-sim" } else { "ios-arm64" },
            "scripts/build/ios-deps.sh codecs",
        );
        gc_shim();
        return;
    }
    // the web (docs/35): the archives here are x86-64 objects; wasm builds of libopus, libvpx and dav1d come with the
    // web build's audio and video (docs/35 W3). Until then their functions are imports of the module, which stop the
    // game with the function's name if a codec is opened.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("emscripten") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let here =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("third_party");
    for (dir, lib, name) in [
        ("opus", "libopus.a", "nxopus"),
        ("vpx", "libvpx.a", "nxvpx"),
        ("dav1d", "libdav1d.a", "nxdav1d"),
    ] {
        let src = here.join(dir).join(lib);
        println!("cargo:rerun-if-changed={}", src.display());
        // MSVC looks for {name}.lib, the gnullvm toolchain for lib{name}.a
        for dst in [
            out.join(format!("{name}.lib")),
            out.join(format!("lib{name}.a")),
        ] {
            std::fs::copy(&src, &dst).unwrap_or_else(|e| panic!("{}: {e}", src.display()));
        }
        println!("cargo:rustc-link-lib=static={name}");
    }
    println!("cargo:rustc-link-search=native={}", out.display());
    // fprintf / fscanf / vsnprintf as functions (the MinGW objects call them; the UCRT has them inline)
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-lib=dylib=legacy_stdio_definitions");
    }
}

/// macOS: the arm64 archives of third_party/{opus,vpx,dav1d}/macos-arm64, linked `static=` under names of their own
/// (so no Homebrew libopus / libvpx / libdav1d on the linker's path can be taken for them) and bundled by rustc into
/// the engine's staticlib. No pkg-config, nothing of the system but libSystem. A missing archive stops the build.
///
/// iOS: the same from `ios-arm64` or `ios-arm64-sim` (`folder`); `rebuild` is the command that makes the archives.
fn apple(folder: &str, rebuild: &str) {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    assert!(
        arch == "aarch64",
        "nxos on Apple targets: the codec archives in src/os/third_party/*/{folder} are arm64 only (target arch {arch}; docs/DECISIONS.md §11: no x86-64 build)"
    );
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let here =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("third_party");
    for (dir, lib, name) in [
        ("opus", "libopus.a", "nxopus"),
        ("vpx", "libvpx.a", "nxvpx"),
        ("dav1d", "libdav1d.a", "nxdav1d"),
    ] {
        let src = here.join(dir).join(folder).join(lib);
        println!("cargo:rerun-if-changed={}", src.display());
        let dst = out.join(format!("lib{name}.a"));
        std::fs::copy(&src, &dst).unwrap_or_else(|e| {
            panic!(
                "{}: {e} (the codec archives are committed there; {rebuild} rebuilds them)",
                src.display()
            )
        });
        println!("cargo:rustc-link-lib=static={name}");
    }
    println!("cargo:rustc-link-search=native={}", out.display());
}

fn linux() {
    println!("cargo:rerun-if-env-changed=NXRS_CODECS");
    if let Some(prefix) = std::env::var_os("NXRS_CODECS") {
        let prefix = std::path::PathBuf::from(prefix);
        let lib = prefix.join("lib");
        for name in ["opus", "vpx", "dav1d", "avcodec", "avutil"] {
            let a = lib.join(format!("lib{name}.a"));
            assert!(a.is_file(), "NXRS_CODECS: {} is missing", a.display());
            println!("cargo:rerun-if-changed={}", a.display());
        }
        println!("cargo:rustc-link-search=native={}", lib.display());
        // avcodec before avutil: a static link resolves left to right
        for name in ["opus", "vpx", "dav1d", "avcodec", "avutil"] {
            println!("cargo:rustc-link-lib=static={name}");
        }
        ffdec(&[prefix.join("include")]);
        return;
    }
    let need = |name: &str, what: &str| {
        pkg_config::Config::new()
            .cargo_metadata(true)
            .probe(name)
            .unwrap_or_else(|e| panic!("{what} ({name}) not found: install its development package (Debian / Ubuntu: lib{name}-dev; FFmpeg: libavcodec-dev libavutil-dev): {e}"))
    };
    need("opus", "libopus");
    need("vpx", "libvpx");
    need("dav1d", "dav1d");
    let avcodec = need("libavcodec", "FFmpeg's libavcodec");
    let avutil = need("libavutil", "FFmpeg's libavutil");
    let includes: Vec<_> = avcodec
        .include_paths
        .into_iter()
        .chain(avutil.include_paths)
        .collect();
    ffdec(&includes);
}

/// macOS and iOS: src/input/gc_apple.m, the GameController and CoreHaptics shim of `input/gc_apple.rs`, compiled
/// for the target and bundled into the staticlib. A game's link names the two frameworks (cc.rs, ios.rs); the
/// crate's own tests and tools get them from here.
fn gc_shim() {
    let src = "src/input/gc_apple.m";
    println!("cargo:rerun-if-changed={src}");
    cc::Build::new()
        .file(src)
        .opt_level(2)
        .flag("-fobjc-arc")
        .flag("-Wno-unguarded-availability-new")
        .compile("nxrs_gc");
    for f in ["GameController", "CoreHaptics", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={f}");
    }
    // iOS: src/desk_ios.m, the UIKit alerts of `desk_ios.rs` (dialogs, the text prompt)
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        let src = "src/desk_ios.m";
        println!("cargo:rerun-if-changed={src}");
        cc::Build::new()
            .file(src)
            .opt_level(2)
            .flag("-fobjc-arc")
            .compile("nxrs_desk_ios");
        println!("cargo:rustc-link-lib=framework=UIKit");
    }
}

/// src/media/ffdec.c, the H.264 / AAC decoder over libavcodec, compiled against `includes`.
fn ffdec(includes: &[std::path::PathBuf]) {
    let src = "src/media/ffdec.c";
    println!("cargo:rerun-if-changed={src}");
    let mut b = cc::Build::new();
    b.file(src).opt_level(2).warnings(true).pic(true);
    for p in includes {
        b.include(p);
    }
    b.compile("nxffdec");
}
