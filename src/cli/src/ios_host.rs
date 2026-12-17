//! The reference host of an iOS game folder (docs/48 §6.1 N2): `nxrs-build ios-host --target ios|ios-sim` writes a
//! minimal UIKit app that owns its own application, brings one game folder's code into its storage and calls the
//! entry of `nxrs_mobile.h`. It proves the contract (docs/LAUNCHER_CONTRACT.md, "iOS game folders") without the
//! mobile launcher: nothing of the engine is linked into it; the engine arrives in the folder it is pointed at.
//!
//! Its source is one Objective-C file, `src/front/adapter/ios_host.m`, carried in this tool and compiled where
//! the host is asked for. Which folder it runs: `-folder <path>` on its command line, else the first line of
//! `Documents/host.txt` (what the Files app can write on a device).

use crate::ios::{self, AppInfo, Target};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const SOURCE: &str = include_str!("../../front/adapter/ios_host.m");
pub const HEADER: &str = include_str!("../../front/adapter/nxrs_mobile.h");
pub const BUNDLE_ID: &str = "com.nxrs.host";

/// The host's bundle id under a prefix: `<prefix>.host` (`NXRS_IOS_BUNDLE_PREFIX`, as a title's app: an explicit
/// app id belongs to one team, so whoever signs names a prefix of their own).
pub fn bundle_id_under(prefix: &str) -> String {
    format!("{prefix}.host")
}
pub const APP: &str = "NxrsHost";
const EXE: &str = "nxrshost";

/// The host needs nothing but the system: its link line names these and no engine library.
pub const HOST_FRAMEWORKS: &[&str] = &["UIKit", "Foundation", "CoreGraphics"];

/// The compiler's arguments after the target and the SDK: one source, ARC, the system's frameworks.
pub fn compile_args(source: &Path, exe: &Path) -> Vec<String> {
    let mut a = vec![
        "-fobjc-arc".to_string(),
        "-O1".to_string(),
        source.display().to_string(),
    ];
    for f in HOST_FRAMEWORKS {
        a.push("-framework".into());
        a.push((*f).into());
    }
    a.push("-o".into());
    a.push(exe.display().to_string());
    a
}

/// `nxrs-build ios-host`: the host app into `outdir`: `NxrsHost.app` for the simulator; for a device
/// `Payload/NxrsHost.app` and `nxrs-host.ipa`, signed with `sign` (an identity's SHA-1, with a profile that
/// covers `com.nxrs.host`) or, without one, unsigned for whoever signs it. Returns what was written.
pub fn host(t: Target, outdir: &Path, sign: Option<&str>) -> Result<Vec<PathBuf>> {
    let app = ios::app_dir(t, outdir, APP);
    let _ = std::fs::remove_dir_all(&app);
    std::fs::create_dir_all(&app).with_context(|| format!("creating {}", app.display()))?;
    let work = outdir.join("obj");
    std::fs::create_dir_all(&work)?;
    let source = work.join("ios_host.m");
    crate::write_if_changed(&source, SOURCE.as_bytes())?;
    crate::write_if_changed(&work.join("nxrs_mobile.h"), HEADER.as_bytes())?;
    let (clang, sdk) = ios::toolchain(t)?;
    let mut cmd = Command::new(&clang);
    cmd.arg("-target")
        .arg(t.triple())
        .arg("-isysroot")
        .arg(&sdk)
        .args(compile_args(&source, &app.join(EXE)));
    if let Err(e) = ios::run(&mut cmd, "the reference host's compile") {
        // a failed compile leaves no half-made app behind
        let _ = std::fs::remove_dir_all(if t == Target::Device { app.parent().unwrap_or(&app) } else { &app });
        return Err(e);
    }
    let from_env = std::env::var("NXRS_IOS_BUNDLE_PREFIX").ok();
    let bundle_id =
        bundle_id_under(&ios::bundle_prefix(from_env.as_deref()).map_err(|e| anyhow::anyhow!(e))?);
    let info = AppInfo {
        exe: EXE,
        bundle_id: &bundle_id,
        display: "nxrs host",
        version: env!("CARGO_PKG_VERSION"),
    };
    ios::finish_app(t, &app, &info, &[ios::ENTITLEMENT_MEMORY])?;
    let mut written = vec![app.clone()];
    if t == Target::Device {
        if let Some(sha1) = sign.filter(|s| !s.eq_ignore_ascii_case("none")) {
            ios::sign_app(&app, sha1, &bundle_id, &[], None)?;
        }
        let ipa = outdir.join("nxrs-host.ipa");
        let bytes = ios::write_ipa(&app, &ipa)?;
        if ios::drop_payload(&app, &ipa, bytes)? {
            written.clear();
        }
        written.push(ipa);
    }
    // the source it was compiled from is scratch (written again by every build)
    if !ios::keep_payload() {
        let _ = std::fs::remove_dir_all(&work);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The host's source speaks the contract's numbers and names, takes its folder from the two places the
    /// documents give, and its link line has no engine in it.
    #[test]
    fn the_host_is_one_file_that_links_nothing_of_the_engine() {
        assert!(HEADER.contains("#define NXRS_MOBILE_INTERFACE 1"));
        assert_eq!(bundle_id_under(ios::BUNDLE_PREFIX), BUNDLE_ID);
        assert!(SOURCE.contains("#define FOLDER_FORMAT 1"));
        assert_eq!(crate::ios_folder::FORMAT, 1);
        assert_eq!(crate::ios_folder::INTERFACE, 1);
        for name in crate::ios_folder::EXPORTS {
            // every exported name is looked up by the host, and declared by the header
            assert!(SOURCE.contains(&format!("\"{}\"", &name[1..])), "{name}");
            assert!(HEADER.contains(&name[1..]), "{name}");
        }
        for word in [
            "host.txt",
            "stringForKey:@\"folder\"",
            "host.log",
            "UIApplicationMain",
            "ended",
        ] {
            assert!(SOURCE.contains(word), "{word}");
        }
        let args = compile_args(Path::new("/w/ios_host.m"), Path::new("/a/nxrshost"));
        assert!(args
            .iter()
            .all(|a| !a.contains("nxfront") && !a.ends_with(".a")));
        assert_eq!(
            args.iter().filter(|a| *a == "-framework").count(),
            HOST_FRAMEWORKS.len()
        );
        assert_eq!(args.last().unwrap(), "/a/nxrshost");
    }

    /// The structure the host fills is the one the engine reads: the same fields in the same order as
    /// docs/48 §4.3 (the engine's side is `front/src/hosted.rs`, 104 bytes on a 64-bit target).
    #[test]
    fn the_header_lists_the_structures_fields_in_the_contracts_order() {
        let fields = [
            "uint32_t size;",
            "uint32_t interface;",
            "void *view;",
            "const char *data_dir;",
            "const char *code_dir;",
            "const char *home_dir;",
            "const char *settings_file;",
            "const char *log_file;",
            "const char *cache_dir;",
            "const char *files_dir;",
            "const char *const *env;",
            "uint32_t env_count;",
            "void (*ended)",
            "void *context;",
        ];
        let mut at = 0;
        for f in fields {
            let found = HEADER[at..]
                .find(f)
                .unwrap_or_else(|| panic!("{f} missing or out of order"));
            at += found + f.len();
        }
    }
}
