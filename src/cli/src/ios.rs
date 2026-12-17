//! iOS outputs (docs/47 P6): an app for a device, packed as an unsigned `.ipa`, or for the simulator on this Mac.
//!
//! An iOS app is one executable: the engine's static library for the target (`libnxfront.a`, MoltenVK and the codecs
//! inside it) and a small `main`, linked by Xcode's clang for `arm64-apple-ios<IOS_MIN>` (or `-simulator`). There is
//! no loader and no code library beside it as on macOS: an app runs only code inside its signed bundle, and one
//! executable is the simplest form of that (nxnative's, `dm/ios/tools/gen_embed.py`).
//!
//! The bundle is flat (`<Name>.app/<executable>`, `Info.plist`, `legal/`). Nothing is signed with an identity. A
//! device executable gets an ad-hoc signature that carries the entitlements, so the tool that signs the app for the
//! player's device finds them (an unsigned executable has none to carry over; nxnative, `dm/ios/tools/build_ipa.sh`).
//! A simulator app is ad-hoc signed whole, which is all the simulator asks. The `.ipa` is a zip of `Payload/<Name>.app`
//! with Unix modes (the executable bit) and zip64 where a size needs it.
//!
//! `ios-probe` builds the probe app (the front end without a game, `front::probe`): the first thing to run on a new
//! device, and this module's packaging without a title.

use anyhow::{anyhow, bail, Context, Result};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The minimum iOS of everything linked: the engine's shims (`src/front/build.rs`) and codec archives
/// (`scripts/build/ios-deps.sh`) are built for it; MoltenVK's objects ask for 15.0.
pub const IOS_MIN: &str = "17.0";
/// The entitlement an unsigned device build asks for (nxnative's one: the bigger titles pass the default limit).
pub const ENTITLEMENT_MEMORY: &str = "com.apple.developer.kernel.increased-memory-limit";
/// More address space than the about 6 GiB iOS gives a process. A 64-bit title needs it: its guest window alone
/// holds 4.5 GiB, and the GPU's allocations failed in what was left (Odyssey's opening, A14 iPad). Only a paid
/// team's explicit app id can be granted it.
pub const ENTITLEMENT_ADDRESSES: &str = "com.apple.developer.kernel.extended-virtual-addressing";

/// What a title's device build asks for. A 64-bit title's code is in the executable (no code libraries); a 32-bit
/// title's 4 GiB map fits without extended addressing.
pub fn device_entitlements(code_libraries: &[String]) -> &'static [&'static str] {
    if code_libraries.is_empty() {
        &[ENTITLEMENT_MEMORY, ENTITLEMENT_ADDRESSES]
    } else {
        &[ENTITLEMENT_MEMORY]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// `--target ios`: a device (`aarch64-apple-ios`).
    Device,
    /// `--target ios-sim`: the simulator on an Apple-silicon Mac (`aarch64-apple-ios-sim`).
    Sim,
}

/// Whether `--sign <value>` goes with `--target <target>`: an identity's fingerprint signs a device app and nothing
/// else. With any other target (a native build, `web`, `ios-sim`) it was silently ignored, and the build's
/// output looked like what had been asked for; it is refused with the reason instead. `none` (and no `--sign`)
/// goes with every target: it asks for nothing.
pub fn sign_goes_with(sign: Option<&str>, target: Option<&str>) -> Result<(), String> {
    let Some(s) = sign.filter(|s| !s.eq_ignore_ascii_case("none")) else {
        return Ok(());
    };
    match target {
        Some("ios") => Ok(()),
        Some("ios-sim") => Err(format!(
            "--sign {s} with --target ios-sim: a simulator app is signed ad-hoc and takes no identity; leave --sign out (or --sign none)"
        )),
        Some(t) => Err(format!(
            "--sign {s} with --target {t}: only an iOS device build (--target ios) is signed with an identity"
        )),
        None => Err(format!(
            "--sign {s} without --target ios: only an iOS device build is signed with an identity; a build for this computer is not"
        )),
    }
}

impl Target {
    pub fn parse(s: &str) -> Option<Target> {
        match s {
            "ios" => Some(Target::Device),
            "ios-sim" => Some(Target::Sim),
            _ => None,
        }
    }
    /// The clang target.
    pub fn triple(self) -> &'static str {
        // IOS_MIN spelled out (a test holds the two together)
        match self {
            Target::Device => "arm64-apple-ios17.0",
            Target::Sim => "arm64-apple-ios17.0-simulator",
        }
    }
    /// The Rust target the engine library is built for.
    pub fn rust(self) -> &'static str {
        match self {
            Target::Device => "aarch64-apple-ios",
            Target::Sim => "aarch64-apple-ios-sim",
        }
    }
    pub fn sdk(self) -> &'static str {
        match self {
            Target::Device => "iphoneos",
            Target::Sim => "iphonesimulator",
        }
    }
    /// The folder of this target's engine library beside nxrs-build.
    pub fn folder(self) -> &'static str {
        match self {
            Target::Device => "ios",
            Target::Sim => "ios-sim",
        }
    }
    /// `DTPlatformName` and `CFBundleSupportedPlatforms`.
    fn platform(self) -> (&'static str, &'static str) {
        match self {
            Target::Device => ("iphoneos", "iPhoneOS"),
            Target::Sim => ("iphonesimulator", "iPhoneSimulator"),
        }
    }
}

/// What the engine's static library needs from the system on iOS (`otool -L` of a linked probe): libc++ for
/// MoltenVK, the Objective-C runtime, the resolver and iconv of the Rust standard library, and the frameworks of the
/// window (UIKit, QuartzCore, CoreGraphics), the renderer (Metal, IOSurface), sound (AudioToolbox, AVFoundation) and
/// movies (VideoToolbox, CoreVideo, CoreMedia).
pub const LIBS: &[&str] = &["-lc++", "-lobjc", "-liconv", "-lresolv"];
pub const FRAMEWORKS: &[&str] = &[
    "UIKit",
    "Metal",
    "QuartzCore",
    "Foundation",
    "CoreFoundation",
    "CoreGraphics",
    "IOSurface",
    "AudioToolbox",
    "AVFoundation",
    "VideoToolbox",
    "CoreVideo",
    "CoreMedia",
    // physical controllers and their rumble (os/src/input/gc_apple.m; front/adapter/ios_pad.m watches for them)
    "GameController",
    "CoreHaptics",
];

/// The app's `main`: where an iOS app keeps what it writes, then the engine's entry (`NXRS_ENTRY`).
///
/// The bundle is read-only on a device, so nothing is written beside the executable: the log goes to
/// `Documents/run.log` (the previous run's kept as `run.prev.log`), the settings file to `Documents/<name>.ini`, and
/// the working folder is `Documents`, which the Files app shows (`UIFileSharingEnabled`). A sideloaded app can be
/// given no environment from outside, so `Documents/env.txt` holds switches, one `KEY=VALUE` a line (`#` comments):
/// nxnative's convention (`dm/ios/Sources/main.m`). The data folder is the bundle's `<name>_data`.
pub const STUB_C: &str = r#"#include <CoreFoundation/CoreFoundation.h>
#include <limits.h>
#include <mach-o/dyld.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

int NXRS_ENTRY(int argc, char **argv);
int nxfront_probe_main(int argc, char **argv);

static void env_file(const char *path) {
    FILE *f = fopen(path, "r");
    char line[2048];
    if (!f) return;
    while (fgets(line, sizeof line, f)) {
        char *s = line, *eq, *end;
        while (*s == ' ' || *s == '\t') s++;
        end = s + strlen(s);
        while (end > s && (end[-1] == '\n' || end[-1] == '\r' || end[-1] == ' ' || end[-1] == '\t')) *--end = 0;
        eq = strchr(s, '=');
        if (*s == '#' || !eq || eq == s) continue;
        *eq = 0;
        if (!getenv(s)) {
            setenv(s, eq + 1, 0);
            fprintf(stderr, "boot: env %s=%s (Documents/env.txt)\n", s, eq + 1);
        }
    }
    fclose(f);
}

/* Marks a file or folder (with what it holds) as not for backups, and says in the log what the system then
   answers for it. A path that does not exist is passed over. */
static void no_backup(const char *path, const char *what) {
    CFURLRef u;
    CFBooleanRef is = NULL;
    if (access(path, F_OK) != 0) return;
    u = CFURLCreateFromFileSystemRepresentation(NULL, (const UInt8 *)path, (CFIndex)strlen(path), false);
    if (!u) return;
    CFURLSetResourcePropertyForKey(u, kCFURLIsExcludedFromBackupKey, kCFBooleanTrue, NULL);
    CFURLClearResourcePropertyCache(u);
    if (!CFURLCopyResourcePropertyForKey(u, kCFURLIsExcludedFromBackupKey, &is, NULL) || !is || !CFBooleanGetValue(is))
        fprintf(stderr, "[RED] boot: Documents/%s could not be kept out of backups\n", what);
    else
        fprintf(stderr, "boot: Documents/%s is kept out of backups\n", what);
    if (is) CFRelease(is);
    CFRelease(u);
}

int main(int argc, char **argv) {
    char self[PATH_MAX], doc[PATH_MAX], a[PATH_MAX + 64], b[PATH_MAX + 64];
    uint32_t size = sizeof self;
    const char *home = getenv("HOME"), *name;
    if (_NSGetExecutablePath(self, &size) != 0) return 1;
    name = strrchr(self, '/');
    name = name ? name + 1 : self;
    snprintf(doc, sizeof doc, "%s/Documents", home ? home : ".");
    mkdir(doc, 0755);
    if (!getenv("NXRS_IOS_STDERR")) {
        snprintf(a, sizeof a, "%s/run.log", doc);
        snprintf(b, sizeof b, "%s/run.prev.log", doc);
        rename(a, b);
        if (freopen(a, "w", stderr)) setvbuf(stderr, NULL, _IOLBF, 0);
    }
    snprintf(a, sizeof a, "%s/env.txt", doc);
    env_file(a);
    /* what grows and can be made again stays out of the device's backups (docs/47 P7): the logs and the captures
       folder (pictures, dumps). The save and the settings stay in. The guest's memory files are in the app's tmp and
       the caches in Library/Caches, which no backup takes */
    snprintf(a, sizeof a, "%s/captures", doc);
    mkdir(a, 0755);
    no_backup(a, "captures");
    snprintf(a, sizeof a, "%s/run.log", doc);
    no_backup(a, "run.log");
    snprintf(a, sizeof a, "%s/run.prev.log", doc);
    no_backup(a, "run.prev.log");
    setenv("NXRS_NAME", name, 0);
    /* the per-user home of the save (<home>/games/<title id>/save, os savehome): Documents, so the Files app
       shows the save and it can be copied in or out */
    setenv("NXRS_DATA_DIR", doc, 0);
    snprintf(a, sizeof a, "%s/%s.ini", doc, name);
    setenv("NXRS_INI", a, 0);
    snprintf(a, sizeof a, "%s_data", self);
    setenv("NXRS_DATA", a, 0);
    snprintf(a, sizeof a, "%s_data/exefs", self);
    setenv("NXRT_EXEFS", a, 0);
    chdir(doc);
    /* NXRS_IOS_PROBE in Documents/env.txt: the probe instead of the game (the device's address space, memory
       limit and GPU into run.log; `fault` also ends it with a deliberate fault, to show the report arrives) */
    if (getenv("NXRS_IOS_PROBE")) return nxfront_probe_main(argc, argv);
    return NXRS_ENTRY(argc, argv);
}
"#;

pub(crate) fn run(cmd: &mut Command, what: &str) -> Result<String> {
    let out = cmd.output().with_context(|| format!("running {what}"))?;
    if !out.status.success() {
        bail!(
            "{what} failed ({}):\n{}{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Xcode's clang and the SDK of a target (`xcrun`): an iOS build needs Xcode with the iOS platform.
pub fn toolchain(t: Target) -> Result<(PathBuf, PathBuf)> {
    let find = |args: &[&str]| -> Result<PathBuf> {
        run(
            Command::new("xcrun").args(["--sdk", t.sdk()]).args(args),
            "xcrun",
        )
        .map(PathBuf::from)
        .with_context(|| {
            format!(
                "an iOS build needs Xcode with the iOS platform (xcrun --sdk {} {})",
                t.sdk(),
                args.join(" ")
            )
        })
    };
    Ok((find(&["--find", "clang"])?, find(&["--show-sdk-path"])?))
}

/// The engine library for a target: `NXRS_ENGINE_IOS_LIB`, else `<target folder>/libnxfront.a` beside nxrs-build
/// (a release), else the development tree's `target/<rust target>/release/libnxfront.a` (nxrs-build runs from
/// `target/release`).
pub fn find_engine(t: Target) -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("NXRS_ENGINE_IOS_LIB") {
        let p = PathBuf::from(p);
        return if p.is_file() {
            Ok(p)
        } else {
            Err(anyhow!(
                "NXRS_ENGINE_IOS_LIB={} does not exist",
                p.display()
            ))
        };
    }
    let here = std::env::current_exe()?.parent().unwrap().to_path_buf();
    let mut tried = vec![here.join(t.folder()).join("libnxfront.a")];
    if let Some(target_dir) = here.parent() {
        tried.push(
            target_dir
                .join(t.rust())
                .join("release")
                .join("libnxfront.a"),
        );
    }
    tried.iter().find(|p| p.is_file()).cloned().ok_or_else(|| {
        anyhow!(
            "the engine library for {} is missing (cargo build --release -p front --target {}, or set NXRS_ENGINE_IOS_LIB); tried {}",
            t.folder(),
            t.rust(),
            tried.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
        )
    })
}

/// Links the app's one executable: the stub `main` entering `entry`, `objects` and libraries given first (a game's
/// code), then the engine library, the system's libraries and frameworks.
pub fn link_exe(
    t: Target,
    entry: &str,
    objects: &[PathBuf],
    work: &Path,
    exe: &Path,
) -> Result<()> {
    let (clang, sdk) = toolchain(t)?;
    let engine = find_engine(t)?;
    std::fs::create_dir_all(work)?;
    let stub = work.join("nxrs_ios_main.c");
    crate::write_if_changed(&stub, STUB_C.as_bytes())?;
    let mut cmd = Command::new(&clang);
    cmd.arg("-target")
        .arg(t.triple())
        .arg("-isysroot")
        .arg(&sdk)
        .arg(format!("-mcpu={}", "apple-m1"))
        .arg("-O1")
        .arg(format!("-DNXRS_ENTRY={entry}"))
        .arg(&stub)
        .args(objects)
        .arg(&engine)
        .args(LIBS);
    for f in FRAMEWORKS {
        cmd.arg("-framework").arg(f);
    }
    cmd.arg("-o").arg(exe);
    run(&mut cmd, "the iOS link")?;
    Ok(())
}

/// What an app's `Info.plist` says about it.
pub struct AppInfo<'a> {
    /// The executable's name in the bundle.
    pub exe: &'a str,
    pub bundle_id: &'a str,
    /// The name under the icon.
    pub display: &'a str,
    pub version: &'a str,
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `Info.plist` (docs/47 P6; the keys of nxnative's `dm/ios/project.yml`, less its own): both device families, no
/// storyboard (`UILaunchScreen` empty), `Documents` shown in the Files app, landscape only, on a phone and
/// on an iPad (full screen there: an iPad app that may be put beside another must take every orientation, and the
/// first iPad run came up portrait, 1640x2310, for a 16:9 picture), no status bar, a game for Game Mode, physical controllers.
pub fn info_plist(t: Target, a: &AppInfo) -> String {
    info_plist_with(t, a, false)
}

/// The icon files `add_icon` writes, as the plist names them (file name stems; UIKit adds `@2x` and `~ipad`).
const ICONS: &[(&str, &str, u32)] = &[
    ("AppIcon60x60", "AppIcon60x60@2x.png", 120),
    ("AppIcon76x76", "AppIcon76x76@2x~ipad.png", 152),
];

/// The title's own icon (a JPEG or PNG, the 256x256 one of its control data) as the app's: scaled by `sips` into
/// the two loose PNG files an app without an asset catalog names in its plist. False when there is no such file.
pub fn add_icon(app: &Path, picture: &Path) -> Result<bool> {
    if !picture.is_file() {
        return Ok(false);
    }
    for (_, file, px) in ICONS {
        run(
            Command::new("sips")
                .args([
                    "-s",
                    "format",
                    "png",
                    "-z",
                    &px.to_string(),
                    &px.to_string(),
                ])
                .arg(picture)
                .arg("--out")
                .arg(app.join(file)),
            "sips (the app icon)",
        )?;
    }
    Ok(true)
}

/// `info_plist`, with the icon keys when the bundle has `add_icon`'s files.
pub fn info_plist_with(t: Target, a: &AppInfo, icon: bool) -> String {
    let (platform, supported) = t.platform();
    let land = "<string>UIInterfaceOrientationLandscapeRight</string><string>UIInterfaceOrientationLandscapeLeft</string>";
    let icons = |stem: &str| {
        format!(
            "<dict><key>CFBundlePrimaryIcon</key><dict><key>CFBundleIconFiles</key><array><string>{stem}</string></array>\
             <key>CFBundleIconName</key><string>AppIcon</string></dict></dict>"
        )
    };
    let caps = format!(
        "{}{}",
        if t == Target::Device {
            "<key>UIRequiredDeviceCapabilities</key><array><string>arm64</string><string>metal</string></array>\n"
        } else {
            ""
        },
        if icon {
            format!(
                "<key>CFBundleIcons</key>{}\n<key>CFBundleIcons~ipad</key>{}\n",
                icons(ICONS[0].0),
                icons(ICONS[1].0)
            )
        } else {
            String::new()
        }
    );
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\
         <key>CFBundleExecutable</key><string>{exe}</string>\n\
         <key>CFBundleIdentifier</key><string>{id}</string>\n\
         <key>CFBundleName</key><string>{name}</string>\n\
         <key>CFBundleDisplayName</key><string>{name}</string>\n\
         <key>CFBundlePackageType</key><string>APPL</string>\n\
         <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>\n\
         <key>CFBundleShortVersionString</key><string>{version}</string>\n\
         <key>CFBundleVersion</key><string>{version}</string>\n\
         <key>CFBundleSupportedPlatforms</key><array><string>{supported}</string></array>\n\
         <key>DTPlatformName</key><string>{platform}</string>\n\
         <key>MinimumOSVersion</key><string>{IOS_MIN}</string>\n\
         <key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array>\n\
         {caps}\
         <key>UILaunchScreen</key><dict/>\n\
         <key>UIFileSharingEnabled</key><true/>\n\
         <key>LSSupportsOpeningDocumentsInPlace</key><true/>\n\
         <key>UISupportedInterfaceOrientations</key><array>{land}</array>\n\
         <key>UISupportedInterfaceOrientations~ipad</key><array>{land}</array>\n\
         <key>UIRequiresFullScreen</key><true/>\n\
         <key>UIStatusBarHidden</key><true/>\n\
         <key>UIViewControllerBasedStatusBarAppearance</key><false/>\n\
         <key>LSApplicationCategoryType</key><string>public.app-category.games</string>\n\
         <key>LSSupportsGameMode</key><true/>\n\
         <key>GCSupportsControllerUserInteraction</key><true/>\n\
         <key>CADisableMinimumFrameDurationOnPhone</key><true/>\n\
         </dict>\n</plist>\n",
        exe = xml(a.exe),
        id = xml(a.bundle_id),
        name = xml(a.display),
        version = xml(a.version),
    )
}

/// The entitlements file of an unsigned device build.
pub fn entitlements_plist(keys: &[&str]) -> String {
    let rows: String = keys
        .iter()
        .map(|k| format!("<key>{}</key><true/>", xml(k)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>{rows}</dict></plist>\n"
    )
}

/// The third parties' notices a shipped app carries (docs/47 C2.4), as a release's `legal/` does: `legal` beside
/// nxrs-build or one folder up (a release), else the development tree's `LICENSE` and `LICENSES/`.
fn legal_sources() -> Vec<PathBuf> {
    let Ok(exe) = std::env::current_exe() else {
        return vec![];
    };
    let here = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
    for dir in [here.join("legal"), here.join("..").join("legal")] {
        if dir.is_dir() {
            return files_of(&dir);
        }
    }
    for root in here.ancestors() {
        if root.join("LICENSES").is_dir() && root.join("LICENSE").is_file() {
            let mut v = vec![root.join("LICENSE")];
            v.extend(files_of(&root.join("LICENSES")));
            return v;
        }
    }
    vec![]
}

fn files_of(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    v.sort();
    v
}

/// The notices of what is linked into every iOS executable; a bundle without one of them is refused.
pub const LEGAL_REQUIRED: &[&str] = &["MoltenVK.txt", "libopus.txt", "libvpx.txt", "dav1d.txt"];

/// The notices into `legal` (an app's, or a game folder's): every source's, and a refusal when one of what every
/// iOS engine links is missing.
pub(crate) fn copy_legal(legal: &Path) -> Result<()> {
    std::fs::create_dir_all(legal)?;
    for src in &legal_sources() {
        let name = src.file_name().unwrap();
        let name = if name == "LICENSE" {
            "nxrs.txt".into()
        } else {
            name.to_os_string()
        };
        std::fs::copy(src, legal.join(name))?;
    }
    for need in LEGAL_REQUIRED {
        if !legal.join(need).is_file() {
            bail!("the licence notice {need} was not found (legal/ beside nxrs-build, or the tree's LICENSES/): an app that links it cannot be packed without it");
        }
    }
    Ok(())
}

/// Finishes `<app>` around an executable already in it: `Info.plist`, `PkgInfo`, `legal/`, then the signature
/// (ad-hoc only): a device build's executable alone, carrying `entitlements`; a simulator app whole.
pub fn finish_app(t: Target, app: &Path, info: &AppInfo, entitlements: &[&str]) -> Result<()> {
    let icon = app.join(ICONS[0].1).is_file();
    std::fs::write(app.join("Info.plist"), info_plist_with(t, info, icon))?;
    std::fs::write(app.join("PkgInfo"), b"APPL????")?;
    copy_legal(&app.join("legal"))?;
    let exe = app.join(info.exe);
    // codesign refuses a file with Finder information or a quarantine attribute
    let _ = Command::new("xattr").arg("-cr").arg(app).status();
    match t {
        Target::Device => {
            let mut cmd = Command::new("codesign");
            cmd.args(["--force", "--sign", "-"]);
            let ent = app.with_extension("entitlements.plist");
            if !entitlements.is_empty() {
                std::fs::write(&ent, entitlements_plist(entitlements))?;
                cmd.arg("--entitlements").arg(&ent);
            }
            run(cmd.arg(&exe), "codesign (ad-hoc, the executable)")?;
            let _ = std::fs::remove_file(&ent);
            // signing a bundle's main executable also seals the bundle (`_CodeSignature/`); that seal is not wanted:
            // data is added after this, and the installing tool replaces it. The entitlements are in the executable
            let _ = std::fs::remove_dir_all(app.join("_CodeSignature"));
        }
        Target::Sim => {
            run(
                Command::new("codesign")
                    .args(["--force", "--sign", "-"])
                    .arg(app),
                "codesign (ad-hoc, the simulator app)",
            )?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- the .ipa (a zip)

const ZIP64_AT: u64 = 0xffff_ffff;

struct Entry {
    name: String,
    mode: u32,
    method: u16,
    crc: u32,
    csize: u64,
    usize: u64,
    offset: u64,
}

fn dos_time() -> (u16, u16) {
    // 1980-01-01 00:00: an archive of the same files is the same bytes
    (0, 0x21)
}

fn zip64_extra(e: &Entry, with_offset: bool) -> Vec<u8> {
    let mut x = Vec::new();
    let mut body = Vec::new();
    body.extend_from_slice(&e.usize.to_le_bytes());
    body.extend_from_slice(&e.csize.to_le_bytes());
    if with_offset {
        body.extend_from_slice(&e.offset.to_le_bytes());
    }
    x.extend_from_slice(&1u16.to_le_bytes());
    x.extend_from_slice(&(body.len() as u16).to_le_bytes());
    x.extend_from_slice(&body);
    x
}

fn local_header(e: &Entry) -> Vec<u8> {
    let (time, date) = dos_time();
    let big = e.usize >= ZIP64_AT || e.csize >= ZIP64_AT;
    let extra = if big { zip64_extra(e, false) } else { vec![] };
    let mut h = Vec::new();
    h.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    h.extend_from_slice(&(if big { 45u16 } else { 20 }).to_le_bytes());
    h.extend_from_slice(&0x0800u16.to_le_bytes()); // names are UTF-8
    h.extend_from_slice(&e.method.to_le_bytes());
    h.extend_from_slice(&time.to_le_bytes());
    h.extend_from_slice(&date.to_le_bytes());
    h.extend_from_slice(&e.crc.to_le_bytes());
    h.extend_from_slice(&(if big { u32::MAX } else { e.csize as u32 }).to_le_bytes());
    h.extend_from_slice(&(if big { u32::MAX } else { e.usize as u32 }).to_le_bytes());
    h.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
    h.extend_from_slice(&(extra.len() as u16).to_le_bytes());
    h.extend_from_slice(e.name.as_bytes());
    h.extend_from_slice(&extra);
    h
}

fn central_header(e: &Entry) -> Vec<u8> {
    let (time, date) = dos_time();
    let big = e.usize >= ZIP64_AT || e.csize >= ZIP64_AT || e.offset >= ZIP64_AT;
    let extra = if big { zip64_extra(e, true) } else { vec![] };
    let mut h = Vec::new();
    h.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    h.extend_from_slice(&((3u16 << 8) | 45).to_le_bytes()); // made on Unix: the mode is in the external attributes
    h.extend_from_slice(&(if big { 45u16 } else { 20 }).to_le_bytes());
    h.extend_from_slice(&0x0800u16.to_le_bytes());
    h.extend_from_slice(&e.method.to_le_bytes());
    h.extend_from_slice(&time.to_le_bytes());
    h.extend_from_slice(&date.to_le_bytes());
    h.extend_from_slice(&e.crc.to_le_bytes());
    h.extend_from_slice(&(if big { u32::MAX } else { e.csize as u32 }).to_le_bytes());
    h.extend_from_slice(&(if big { u32::MAX } else { e.usize as u32 }).to_le_bytes());
    h.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
    h.extend_from_slice(&(extra.len() as u16).to_le_bytes());
    h.extend_from_slice(&[0u8; 6]); // comment length, disk, internal attributes (2 bytes each)
    h.extend_from_slice(&(e.mode << 16).to_le_bytes());
    h.extend_from_slice(&(if big { u32::MAX } else { e.offset as u32 }).to_le_bytes());
    h.extend_from_slice(e.name.as_bytes());
    h.extend_from_slice(&extra);
    h
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf, bool)>) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = format!("{prefix}{}", e.file_name().to_string_lossy());
        let path = e.path();
        if path.is_dir() {
            out.push((format!("{name}/"), path.clone(), true));
            walk(&path, &format!("{name}/"), out)?;
        } else {
            out.push((name, path, false));
        }
    }
    Ok(())
}

/// Writes `<ipa>`: `Payload/<app folder's name>/...`, every file deflated (or stored when that is not smaller, for
/// files read whole), folders as entries, Unix modes kept, zip64 where a size or an offset needs it.
///
/// A write that fails removes its own `<ipa>.part` (a partial copy of the game); the previous `<ipa>` is untouched
/// until the finished one replaces it.
pub fn write_ipa(app: &Path, ipa: &Path) -> Result<u64> {
    let r = write_ipa_part(app, ipa);
    if r.is_err() {
        let _ = std::fs::remove_file(ipa.with_extension("ipa.part"));
    }
    r
}

/// Whether `NXRS_KEEP_PAYLOAD` asks to keep a device build's `Payload/<name>.app` beside its `.ipa`.
pub fn keep_payload() -> bool {
    std::env::var_os("NXRS_KEEP_PAYLOAD").is_some_and(|v| !v.is_empty() && v != "0")
}

/// The `.ipa` just written is the whole zip: its length is what `write_ipa` returned, it starts with a local
/// header and ends with the end-of-central-directory record. A cheap check made before anything it replaces is
/// deleted (a full `unzip -t` of a 5 GB file is the build's own verification step, not this one).
pub fn ipa_is_whole(ipa: &Path, bytes: u64) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(ipa) else { return false };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return false };
    if len != bytes || len < 22 {
        return false;
    }
    let (mut head, mut tail) = ([0u8; 4], [0u8; 22]);
    f.read_exact(&mut head).is_ok()
        && head == [0x50, 0x4b, 0x03, 0x04]
        && f.seek(SeekFrom::Start(len - 22)).is_ok()
        && f.read_exact(&mut tail).is_ok()
        && tail[..4] == [0x50, 0x4b, 0x05, 0x06]
}

/// After a device build's `.ipa` is written: removes `Payload/` (the app the `.ipa` zips: a second full copy of the
/// game) unless `NXRS_KEEP_PAYLOAD` asks to keep it. Only when the `.ipa` is whole, and only a folder named
/// `Payload`. Returns whether it was removed.
pub fn drop_payload(app: &Path, ipa: &Path, bytes: u64) -> Result<bool> {
    remove_payload(keep_payload(), app, ipa, bytes)
}

fn remove_payload(keep: bool, app: &Path, ipa: &Path, bytes: u64) -> Result<bool> {
    if keep || !ipa_is_whole(ipa, bytes) {
        return Ok(false);
    }
    match app.parent() {
        Some(p) if p.file_name().is_some_and(|n| n == "Payload") => {
            std::fs::remove_dir_all(p).with_context(|| format!("removing {}", p.display()))?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn write_ipa_part(app: &Path, ipa: &Path) -> Result<u64> {
    // (an iOS app is packed on a Mac; the other hosts only compile this)
    #[cfg(unix)]
    let mode_of = |m: &std::fs::Metadata| {
        use std::os::unix::fs::PermissionsExt;
        m.permissions().mode() & 0o777
    };
    #[cfg(not(unix))]
    let mode_of = |_: &std::fs::Metadata| 0o644u32;
    let app_name = app
        .file_name()
        .ok_or_else(|| anyhow!("{}: not an app folder", app.display()))?
        .to_string_lossy()
        .into_owned();
    let mut files = vec![
        ("Payload/".to_string(), app.to_path_buf(), true),
        (format!("Payload/{app_name}/"), app.to_path_buf(), true),
    ];
    walk(app, &format!("Payload/{app_name}/"), &mut files)?;
    let part = ipa.with_extension("ipa.part");
    let mut out =
        std::fs::File::create(&part).with_context(|| format!("creating {}", part.display()))?;
    let mut entries = Vec::new();
    for (name, path, is_dir) in files {
        let offset = out.stream_position()?;
        if is_dir {
            let e = Entry {
                name,
                mode: 0o040755,
                method: 0,
                crc: 0,
                csize: 0,
                usize: 0,
                offset,
            };
            out.write_all(&local_header(&e))?;
            entries.push(e);
            continue;
        }
        let meta = std::fs::metadata(&path)?;
        let mode = 0o100000 | mode_of(&meta);
        let mut e = Entry {
            name,
            mode,
            method: 8,
            crc: 0,
            csize: 0,
            usize: meta.len(),
            offset,
        };
        // the header first with the sizes it will have (zip64 or not is decided by the file's own size; a deflate
        // stream is never much larger than its input), then the data, then the header again with the CRC
        out.write_all(&local_header(&e))?;
        let data_at = out.stream_position()?;
        let mut src =
            std::fs::File::open(&path).with_context(|| format!("reading {}", path.display()))?;
        let mut crc = flate2::Crc::new();
        let mut enc = flate2::write::DeflateEncoder::new(&mut out, flate2::Compression::new(6));
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            crc.update(&buf[..n]);
            enc.write_all(&buf[..n])?;
        }
        enc.finish()?;
        let end = out.stream_position()?;
        e.crc = crc.sum();
        e.csize = end - data_at;
        if e.csize >= ZIP64_AT && e.usize < ZIP64_AT {
            bail!(
                "{}: its compressed size passed 4 GiB while its own size did not",
                e.name
            );
        }
        out.seek(SeekFrom::Start(offset))?;
        out.write_all(&local_header(&e))?;
        out.seek(SeekFrom::Start(end))?;
        entries.push(e);
    }
    let cd_at = out.stream_position()?;
    for e in &entries {
        out.write_all(&central_header(e))?;
    }
    let cd_size = out.stream_position()? - cd_at;
    let n = entries.len() as u64;
    if n >= 0xffff || cd_at >= ZIP64_AT || cd_size >= ZIP64_AT {
        let z64_at = out.stream_position()?;
        let mut r = Vec::new();
        r.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
        r.extend_from_slice(&44u64.to_le_bytes());
        r.extend_from_slice(&((3u16 << 8) | 45).to_le_bytes());
        r.extend_from_slice(&45u16.to_le_bytes());
        r.extend_from_slice(&[0u8; 8]);
        r.extend_from_slice(&n.to_le_bytes());
        r.extend_from_slice(&n.to_le_bytes());
        r.extend_from_slice(&cd_size.to_le_bytes());
        r.extend_from_slice(&cd_at.to_le_bytes());
        r.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes());
        r.extend_from_slice(&z64_at.to_le_bytes());
        r.extend_from_slice(&1u32.to_le_bytes());
        out.write_all(&r)?;
    }
    let mut end = Vec::new();
    end.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    end.extend_from_slice(&[0u8; 4]);
    end.extend_from_slice(&(n.min(0xffff) as u16).to_le_bytes());
    end.extend_from_slice(&(n.min(0xffff) as u16).to_le_bytes());
    end.extend_from_slice(&(cd_size.min(ZIP64_AT) as u32).to_le_bytes());
    end.extend_from_slice(&(cd_at.min(ZIP64_AT) as u32).to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    out.write_all(&end)?;
    let size = out.stream_position()?;
    drop(out);
    std::fs::rename(&part, ipa)
        .with_context(|| format!("{} -> {}", part.display(), ipa.display()))?;
    Ok(size)
}

// ---------------------------------------------------------------- a title's app

/// Where a title's app is built in its output folder: `Payload/<name>.app` for a device (what the `.ipa` zips),
/// `<name>.app` for the simulator. The data folder is made inside it from the start (`<app>/<name>_data`), so a
/// multi-gigabyte RomFS is written once and never moved.
pub fn app_dir(t: Target, outdir: &Path, name: &str) -> PathBuf {
    match t {
        Target::Device => outdir.join("Payload").join(format!("{name}.app")),
        Target::Sim => outdir.join(format!("{name}.app")),
    }
}

/// An ad-hoc signature on a code library inside the bundle (a 32-bit title's module libraries, `code32/*.dylib`):
/// iOS loads only signed code, and whoever signs the app for a device signs these again, each before the app
/// (docs/waves/IOS-IPA.md, "Signing order").
pub fn sign_library(lib: &Path) -> Result<()> {
    let _ = Command::new("xattr").arg("-c").arg(lib).status();
    run(
        Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(lib),
        "codesign (ad-hoc, a code library)",
    )
    .map(|_| ())
}

/// The prefix of every bundle id this tool makes unless `--bundle-prefix` (or `NXRS_IOS_BUNDLE_PREFIX`) names
/// another: the one line to change when the owner settles the id (docs/waves/IOS-IPA.md §8d).
pub const BUNDLE_PREFIX: &str = "com.nxrs";

/// The bundle-id prefix to use: `given` (the option, else the environment's) when it is one, else `BUNDLE_PREFIX`.
/// A prefix is labels of letters, digits and hyphens joined by dots, as a bundle id's are; anything else is
/// refused by name instead of reaching a plist the device would refuse.
pub fn bundle_prefix(given: Option<&str>) -> Result<String, String> {
    let Some(p) = given.map(str::trim).filter(|p| !p.is_empty()) else {
        return Ok(BUNDLE_PREFIX.into());
    };
    let label = |l: &str| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if p.len() > 100 || !p.split('.').all(label) {
        return Err(format!(
            "--bundle-prefix {p}: a bundle id's prefix is labels of letters, digits and hyphens joined by dots \
             (as {BUNDLE_PREFIX})"
        ));
    }
    Ok(p.into())
}

/// A title's bundle id: `<prefix>.t<title id, 16 hex digits, lower case>`.
pub fn title_bundle_id_under(prefix: &str, title_id: u64) -> String {
    format!("{prefix}.t{title_id:016x}")
}

/// A title's bundle id under the default prefix: `com.nxrs.t<title id, 16 hex digits, lower case>`.
pub fn title_bundle_id(title_id: u64) -> String {
    title_bundle_id_under(BUNDLE_PREFIX, title_id)
}

/// Where a title's code libraries are, relative to the data folder inside the app (what `a32.tsv` names, and the
/// folder every signing tool looks into for nested code).
pub const CODE_FOLDER: &str = "../Frameworks";

/// The same libraries relative to the app (what a signer and `build.json` name): `Frameworks/<module>.dylib`.
pub fn library_paths<'a>(modules: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    modules
        .into_iter()
        .map(|m| format!("Frameworks/{m}.dylib"))
        .collect()
}

/// `build.json` beside a title's app: what was built, for the launcher and for whoever signs it. The app is on
/// disk (`app_kept`).
#[cfg(test)]
pub fn build_json(
    t: Target,
    info: &AppInfo,
    app: &Path,
    ipa: Option<&Path>,
    libraries: &[String],
    signed: Option<&Signed>,
) -> String {
    build_json_with(t, info, app, ipa, libraries, signed, true)
}

/// [`build_json`]; an app that is not kept (a device build's `Payload/`, removed once the `.ipa` is whole) is
/// named by its path inside the `.ipa` and `"app_kept"` is false.
pub fn build_json_with(
    t: Target,
    info: &AppInfo,
    app: &Path,
    ipa: Option<&Path>,
    libraries: &[String],
    signed: Option<&Signed>,
    app_kept: bool,
) -> String {
    let app_name = app.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let app_path = if app_kept { app.display().to_string() } else { format!("Payload/{app_name}") };
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let signature = match signed {
        Some(s) => {
            serde_json::json!({"identity": s.sha1, "teamId": s.team_id, "teamName": s.team_name,
            "profile": s.profile.display().to_string()})
        }
        None => serde_json::json!("ad-hoc (no identity)"),
    };
    serde_json::to_string_pretty(&serde_json::json!({
        "contract": crate::CONTRACT,
        "target": t.folder(),
        "triple": t.triple(),
        "minimum_ios": IOS_MIN,
        "bundle_id": info.bundle_id,
        "name": info.display,
        "version": info.version,
        "app": app_path,
        "app_kept": app_kept,
        "executable": info.exe,
        "data": format!("{}_data", info.exe),
        "code_libraries": libraries,
        "signature": signature,
        // (a signed app's entitlements are its profile's)
        "entitlements": if t == Target::Device && signed.is_none() { device_entitlements(libraries) } else { &[] },
        "ipa": ipa.map(|p| p.display().to_string()),
        "ipa_bytes": ipa.map(size),
    }))
    .unwrap_or_default()
        + "\n"
}

// ---------------------------------------------------------------- `--sign <sha1>`

/// How a signed app was signed.
#[derive(Clone, Debug)]
pub struct Signed {
    pub sha1: String,
    pub team_id: String,
    pub team_name: String,
    pub profile: PathBuf,
}

/// What signing needs to know of a provisioning profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub path: PathBuf,
    pub team_id: String,
    /// `<team id>.<bundle id>`, or `<team id>.*` for a wildcard profile
    pub app_id: String,
    /// `YYYY-MM-DDTHH:MM:SSZ`
    pub expires: String,
    /// the SHA-1 (upper-case hex) of each certificate the profile allows
    pub certificates: Vec<String>,
}

/// The identity `--sign <sha1>` names, or why the build cannot be signed with it. Never another identity.
pub fn pick_identity<'a>(
    list: &'a [crate::iosident::Identity],
    sha1: &str,
    now: &str,
) -> Result<&'a crate::iosident::Identity> {
    let want = sha1.trim().to_ascii_uppercase();
    if want.len() != 40 || !want.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("--sign takes an identity's SHA-1 (40 hex digits, as nxrs-build ios-identities lists them) or none, not {sha1:?}");
    }
    let id = list
        .iter()
        .find(|i| i.sha1.eq_ignore_ascii_case(&want))
        .ok_or_else(|| {
            anyhow!(
                "no code-signing identity with SHA-1 {want} is in the keychain: nothing was signed"
            )
        })?;
    if !id.not_after.is_empty() && id.not_after.as_str() < now {
        bail!(
            "the identity {want} ({}) expired on {}: nothing was signed",
            id.team_name,
            id.not_after
        );
    }
    if !id.valid {
        bail!(
            "the keychain does not accept the identity {want} ({}) for code signing{}: nothing was signed",
            id.team_name,
            if id.problem.is_empty() { String::new() } else { format!(" ({})", id.problem) }
        );
    }
    Ok(id)
}

/// The profile that lets `identity` sign `bundle_id`: of its team, for this bundle id (exactly, before a wildcard),
/// not expired, and naming the certificate. The reason when there is none.
pub fn pick_profile<'a>(
    profiles: &'a [Profile],
    identity: &crate::iosident::Identity,
    bundle_id: &str,
    now: &str,
) -> Result<&'a Profile> {
    let team = &identity.team_id;
    let of_team: Vec<&Profile> = profiles.iter().filter(|p| &p.team_id == team).collect();
    if of_team.is_empty() {
        bail!("no provisioning profile of the team {} ({team}) is on this Mac: Xcode makes one for a registered device (docs/47 §D1); nothing was signed", identity.team_name);
    }
    let exact = format!("{team}.{bundle_id}");
    let wild = format!("{team}.*");
    let for_app: Vec<&Profile> = [&exact, &wild]
        .iter()
        .flat_map(|id| of_team.iter().copied().filter(move |p| &&p.app_id == id))
        .collect();
    if for_app.is_empty() {
        bail!("the team {} ({team}) has no provisioning profile for the bundle id {bundle_id} on this Mac ({} of its profiles are for other apps); nothing was signed", identity.team_name, of_team.len());
    }
    let live: Vec<&Profile> = for_app
        .iter()
        .copied()
        .filter(|p| p.expires.as_str() >= now)
        .collect();
    if live.is_empty() {
        bail!("the provisioning profile for {bundle_id} expired ({}): Xcode renews it with the device attached; nothing was signed", for_app[0].expires);
    }
    live.into_iter()
        .find(|p| p.certificates.iter().any(|c| c.eq_ignore_ascii_case(&identity.sha1)))
        .ok_or_else(|| anyhow!("the provisioning profile for {bundle_id} does not name the certificate {}: nothing was signed", identity.sha1))
}

/// The `application-identifier` entitlement of a signed app: always the concrete `<team>.<bundle id>`, also under
/// a wildcard profile.
pub fn app_identifier(team_id: &str, bundle_id: &str) -> String {
    format!("{team_id}.{bundle_id}")
}

/// Reads one `.mobileprovision` (`security cms -D`, then `plutil` for the fields; each certificate's SHA-1 by
/// `shasum`). None when it is not a profile these tools read.
fn read_profile(path: &Path, work: &Path) -> Option<Profile> {
    let plist = work.join("profile.plist");
    let decoded = Command::new("security")
        .args(["cms", "-D", "-i"])
        .arg(path)
        .output()
        .ok()?;
    if !decoded.status.success() {
        return None;
    }
    std::fs::write(&plist, &decoded.stdout).ok()?;
    let field = |key: &str| {
        run(
            Command::new("plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&plist),
            "plutil",
        )
        .ok()
    };
    let mut certificates = vec![];
    for n in 0..16 {
        let Some(b64) = field(&format!("DeveloperCertificates.{n}")) else {
            break;
        };
        let der = work.join("certificate.b64");
        std::fs::write(&der, b64).ok()?;
        let sum = run(
            Command::new("sh")
                .arg("-c")
                .arg("base64 -D -i \"$0\" | shasum -a 1")
                .arg(&der),
            "shasum",
        )
        .ok()?;
        certificates.push(
            sum.split_whitespace()
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase(),
        );
    }
    Some(Profile {
        path: path.to_path_buf(),
        team_id: field("TeamIdentifier.0")?,
        app_id: field("Entitlements.application-identifier")?,
        expires: field("ExpirationDate")?,
        certificates,
    })
}

/// Where Xcode keeps provisioning profiles.
fn profile_dirs() -> Vec<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    vec![
        home.join("Library/Developer/Xcode/UserData/Provisioning Profiles"),
        home.join("Library/MobileDevice/Provisioning Profiles"),
    ]
}

/// Signs a device app with exactly the identity `sha1` (docs/LAUNCHER_CONTRACT.md, iOS builds; the order of
/// docs/waves/IOS-IPA.md): each code library in `Frameworks/` first, the profile in as `embedded.mobileprovision`,
/// the app last with the profile's entitlements; then `codesign --verify --deep --strict` and the team read back.
/// Any failure is the build's failure: there is no other identity and no unsigned result. `profiles`: the folders
/// to look for a profile in (None: Xcode's).
pub fn sign_app(
    app: &Path,
    sha1: &str,
    bundle_id: &str,
    libraries: &[String],
    profiles: Option<&[PathBuf]>,
) -> Result<Signed> {
    let now = crate::iosident::utc(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    );
    let keychain = crate::iosident::keychain()
        .map_err(|e| anyhow!("the keychain could not be read ({e}): nothing was signed"))?;
    let identity = pick_identity(&keychain, sha1, &now)?;
    let work = app.with_extension("signing");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let dirs = profiles
        .map(<[PathBuf]>::to_vec)
        .unwrap_or_else(profile_dirs);
    let found: Vec<Profile> = dirs
        .iter()
        .flat_map(|d| files_of(d))
        .filter(|p| p.extension().is_some_and(|x| x == "mobileprovision"))
        .filter_map(|p| read_profile(&p, &work))
        .collect();
    let profile = pick_profile(&found, identity, bundle_id, &now).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&work);
    })?;
    let result = (|| -> Result<()> {
        let _ = Command::new("xattr").arg("-cr").arg(app).status();
        for lib in libraries {
            run(
                Command::new("codesign")
                    .args(["--force", "--sign", &identity.sha1])
                    .arg(app.join(lib)),
                "codesign (a code library)",
            )?;
        }
        std::fs::copy(&profile.path, app.join("embedded.mobileprovision"))?;
        let decoded = work.join("profile.plist");
        std::fs::write(
            &decoded,
            Command::new("security")
                .args(["cms", "-D", "-i"])
                .arg(&profile.path)
                .output()?
                .stdout,
        )?;
        let entitlements = work.join("entitlements.plist");
        run(
            Command::new("plutil")
                .args(["-extract", "Entitlements", "xml1", "-o"])
                .arg(&entitlements)
                .arg(&decoded),
            "plutil (the profile's entitlements)",
        )?;
        // a wildcard profile says `<team>.*`: the app's own entitlement names this app (an explicit bundle id can
        // be registered by one team only, across all of Apple's, so a wildcard profile is the usual case for a
        // title someone else built first; docs/waves/IOS-IPA.md §8d)
        run(
            Command::new("plutil")
                .args(["-replace", "application-identifier", "-string"])
                .arg(app_identifier(&identity.team_id, bundle_id))
                .arg(&entitlements),
            "plutil (the app's identifier)",
        )?;
        run(
            Command::new("codesign")
                .args(["--force", "--sign", &identity.sha1, "--entitlements"])
                .arg(&entitlements)
                .arg(app),
            "codesign (the app)",
        )?;
        run(
            Command::new("codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(app),
            "codesign --verify",
        )?;
        let shown = Command::new("codesign").args(["-dv"]).arg(app).output()?;
        let shown = String::from_utf8_lossy(&shown.stderr).into_owned();
        let team = shown
            .lines()
            .find_map(|l| l.strip_prefix("TeamIdentifier="))
            .unwrap_or_default();
        if team != identity.team_id {
            bail!(
                "the signed app's team reads back as {team:?}, not {}",
                identity.team_id
            );
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    result?;
    Ok(Signed {
        sha1: identity.sha1.clone(),
        team_id: identity.team_id.clone(),
        team_name: identity.team_name.clone(),
        profile: profile.path.clone(),
    })
}

// ---------------------------------------------------------------- the probe app

/// `nxrs-build ios-probe`: the probe app into `outdir`: `NxrsProbe.app` (a simulator build: install it with
/// `xcrun simctl install`), and for a device also `nxrs-probe.ipa`, unsigned. Returns what was written.
pub fn probe(t: Target, outdir: &Path) -> Result<Vec<PathBuf>> {
    let app = match t {
        Target::Device => outdir.join("Payload").join("NxrsProbe.app"),
        Target::Sim => outdir.join("NxrsProbe.app"),
    };
    let _ = std::fs::remove_dir_all(&app);
    std::fs::create_dir_all(&app).with_context(|| format!("creating {}", app.display()))?;
    let info = AppInfo {
        exe: "nxrsprobe",
        bundle_id: "com.nxrs.probe",
        display: "nxrs probe",
        version: env!("CARGO_PKG_VERSION"),
    };
    // a failed link or finish leaves no half-made app behind
    let made = link_exe(t, "nxfront_probe_main", &[], &outdir.join("obj"), &app.join(info.exe))
        .and_then(|()| finish_app(t, &app, &info, &[ENTITLEMENT_MEMORY]));
    if let Err(e) = made {
        let _ = std::fs::remove_dir_all(if t == Target::Device { app.parent().unwrap_or(&app) } else { &app });
        return Err(e);
    }
    let mut written = vec![app.clone()];
    if t == Target::Device {
        let ipa = outdir.join("nxrs-probe.ipa");
        let bytes = write_ipa(&app, &ipa)?;
        if drop_payload(&app, &ipa, bytes)? {
            written.clear();
        }
        written.push(ipa);
    }
    Ok(written)
}

/// `--sign`: which identity and which profile, and every way it refuses. No real identity, team or fingerprint
/// appears here; the signing itself (a real identity and its profile) is not exercised by any test.
#[cfg(test)]
mod sign_tests {
    use super::*;
    use crate::iosident::Identity;

    const A: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const B: &str = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
    const NOW: &str = "2026-06-01T00:00:00Z";

    fn identity(sha1: &str, team: &str, valid: bool, not_after: &str) -> Identity {
        Identity {
            sha1: sha1.into(),
            name: format!("Development: someone ({team})"),
            team_id: team.into(),
            team_name: format!("Team {team}"),
            not_before: "2025-01-01T00:00:00Z".into(),
            not_after: not_after.into(),
            valid,
            problem: if valid {
                String::new()
            } else {
                "CSSMERR_TP_CERT_EXPIRED".into()
            },
        }
    }

    fn profile(team: &str, app: &str, expires: &str, certs: &[&str]) -> Profile {
        Profile {
            path: PathBuf::from(format!("/profiles/{team}-{app}.mobileprovision")),
            team_id: team.into(),
            app_id: format!("{team}.{app}"),
            expires: expires.into(),
            certificates: certs.iter().map(|c| c.to_string()).collect(),
        }
    }

    #[test]
    fn sign_picks_exactly_the_named_identity_or_refuses() {
        let list = [
            identity(A, "TEAMAAAAAA", true, "2027-01-01T00:00:00Z"),
            identity(B, "TEAMBBBBBB", true, "2027-01-01T00:00:00Z"),
        ];
        assert_eq!(pick_identity(&list, B, NOW).unwrap().team_id, "TEAMBBBBBB");
        // either case, as the contract says
        assert_eq!(
            pick_identity(&list, &A.to_lowercase(), NOW).unwrap().sha1,
            A
        );
        // an unknown fingerprint is never answered with another identity
        let e = pick_identity(&list, "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC", NOW)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("no code-signing identity") && e.contains("nothing was signed"),
            "{e}"
        );
        // a name or a prefix is not a fingerprint
        for bad in ["Apple Development", "AAAA", ""] {
            assert!(pick_identity(&list, bad, NOW)
                .unwrap_err()
                .to_string()
                .contains("40 hex digits"));
        }
    }

    #[test]
    fn sign_refuses_an_expired_or_unaccepted_identity() {
        let list = [
            identity(A, "TEAMAAAAAA", true, "2026-01-01T00:00:00Z"),
            identity(B, "TEAMBBBBBB", false, "2027-01-01T00:00:00Z"),
        ];
        assert!(pick_identity(&list, A, NOW)
            .unwrap_err()
            .to_string()
            .contains("expired on 2026-01-01"));
        let e = pick_identity(&list, B, NOW).unwrap_err().to_string();
        assert!(
            e.contains("does not accept") && e.contains("CSSMERR_TP_CERT_EXPIRED"),
            "{e}"
        );
    }

    #[test]
    fn sign_needs_a_live_profile_of_the_team_for_the_bundle_id_naming_the_certificate() {
        let id = identity(A, "TEAMAAAAAA", true, "2027-01-01T00:00:00Z");
        let live = "2026-06-05T00:00:00Z";
        // none of the team (another team's profile for the same app is not taken)
        let other = [profile("TEAMBBBBBB", "com.x.game", live, &[A])];
        assert!(pick_profile(&other, &id, "com.x.game", NOW)
            .unwrap_err()
            .to_string()
            .contains("no provisioning profile of the team"));
        // of the team, for another app
        let wrong = [profile("TEAMAAAAAA", "com.x.other", live, &[A])];
        assert!(pick_profile(&wrong, &id, "com.x.game", NOW)
            .unwrap_err()
            .to_string()
            .contains("no provisioning profile for the bundle id com.x.game"));
        // expired
        let old = [profile(
            "TEAMAAAAAA",
            "com.x.game",
            "2026-05-01T00:00:00Z",
            &[A],
        )];
        assert!(pick_profile(&old, &id, "com.x.game", NOW)
            .unwrap_err()
            .to_string()
            .contains("expired"));
        // not naming this certificate
        let cert = [profile("TEAMAAAAAA", "com.x.game", live, &[B])];
        assert!(pick_profile(&cert, &id, "com.x.game", NOW)
            .unwrap_err()
            .to_string()
            .contains("does not name the certificate"));
        // the exact app id before a wildcard; a wildcard when there is no exact one
        let both = [
            profile("TEAMAAAAAA", "*", live, &[A]),
            profile("TEAMAAAAAA", "com.x.game", live, &[A]),
        ];
        assert_eq!(
            pick_profile(&both, &id, "com.x.game", NOW).unwrap().app_id,
            "TEAMAAAAAA.com.x.game"
        );
        assert_eq!(
            pick_profile(&both[..1], &id, "com.x.game", NOW)
                .unwrap()
                .app_id,
            "TEAMAAAAAA.*"
        );
        // under a wildcard profile the app's own entitlement still names the app
        assert_eq!(
            app_identifier(&id.team_id, "com.x.game"),
            "TEAMAAAAAA.com.x.game"
        );
    }

    /// The whole step against this Mac's keychain with a fingerprint no certificate has: refused, nothing changed.
    #[cfg(target_os = "macos")]
    #[test]
    fn sign_app_with_an_unknown_fingerprint_fails_and_leaves_the_app_alone() {
        let dir = std::env::temp_dir().join(format!("nxrs-sign-test-{}", std::process::id()));
        let app = dir.join("Payload").join("X.app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("x"), b"x").unwrap();
        let e = sign_app(
            &app,
            "0000000000000000000000000000000000000000",
            "com.x.game",
            &[],
            Some(&[]),
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("no code-signing identity") || e.contains("keychain"),
            "{e}"
        );
        assert!(
            !app.join("embedded.mobileprovision").exists() && !app.join("_CodeSignature").exists()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn tool(cmd: &mut Command) -> String {
        let out = cmd.output().expect("the tool runs");
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    /// A stand-in app: an executable (a host program, as the signing step needs a Mach-O), a data file, a folder.
    fn stand_in(dir: &Path) -> PathBuf {
        let app = dir.join("Payload").join("Stand In.app");
        std::fs::create_dir_all(app.join("standin_data").join("romfs")).unwrap();
        std::fs::write(dir.join("m.c"), "int main(void) { return 0; }\n").unwrap();
        let ok = Command::new("cc")
            .arg(dir.join("m.c"))
            .arg("-o")
            .arg(app.join("standin"))
            .status()
            .unwrap()
            .success();
        assert!(ok, "the stand-in executable compiles");
        std::fs::write(
            app.join("standin_data").join("romfs").join("a.bin"),
            vec![7u8; 300_000],
        )
        .unwrap();
        app
    }

    #[test]
    fn ios_device_bundle_has_the_plist_the_notices_and_the_entitlement_in_an_ad_hoc_signature() {
        let dir = std::env::temp_dir().join(format!("nxrs-ios-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = stand_in(&dir);
        let info = AppInfo {
            exe: "standin",
            bundle_id: "com.nxrs.standin",
            display: "Stand <In>",
            version: "1.2",
        };
        finish_app(Target::Device, &app, &info, &[ENTITLEMENT_MEMORY]).unwrap();
        let plist = tool(
            Command::new("plutil")
                .args(["-p"])
                .arg(app.join("Info.plist")),
        );
        for want in [
            "\"CFBundleExecutable\" => \"standin\"",
            "\"CFBundleIdentifier\" => \"com.nxrs.standin\"",
            "\"CFBundleDisplayName\" => \"Stand <In>\"",
            "\"MinimumOSVersion\" => \"17.0\"",
            "\"UIFileSharingEnabled\" => true",
            "\"LSSupportsOpeningDocumentsInPlace\" => true",
            "\"UILaunchScreen\"",
            "\"UIRequiredDeviceCapabilities\"",
            "\"DTPlatformName\" => \"iphoneos\"",
        ] {
            assert!(plist.contains(want), "Info.plist lacks {want}:\n{plist}");
        }
        for need in LEGAL_REQUIRED {
            assert!(app.join("legal").join(need).is_file(), "legal/{need}");
        }
        let signed = tool(
            Command::new("codesign")
                .args(["-d", "--entitlements", "-", "-vv"])
                .arg(app.join("standin")),
        );
        assert!(
            signed.contains(ENTITLEMENT_MEMORY),
            "the entitlement is in the signature:\n{signed}"
        );
        assert!(
            signed.contains("Signature=adhoc"),
            "an ad-hoc signature, no identity:\n{signed}"
        );
        assert!(
            !app.join("_CodeSignature").exists(),
            "no bundle seal is packed"
        );
        // no entitlement asked: none carried
        finish_app(Target::Device, &app, &info, &[]).unwrap();
        let signed = tool(
            Command::new("codesign")
                .args(["-d", "--entitlements", "-"])
                .arg(app.join("standin")),
        );
        assert!(!signed.contains(ENTITLEMENT_MEMORY));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// BUILD-CLEANUP2: a whole `.ipa` lets `Payload/` go (and only `Payload/`); a short or missing one, or the
    /// keep switch, leaves it; a failed write removes its `.part` and leaves the previous `.ipa` as it was.
    #[test]
    fn a_whole_ipa_removes_payload_and_a_failed_write_leaves_the_previous_output() {
        let dir = std::env::temp_dir().join(format!("nxrs-payload-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = stand_in(&dir);
        let ipa = dir.join("out.ipa");
        let bytes = write_ipa(&app, &ipa).unwrap();
        assert!(ipa_is_whole(&ipa, bytes) && !ipa_is_whole(&ipa, bytes + 1));
        assert!(!dir.join("out.ipa.part").exists());
        // kept: the switch, a wrong size, no .ipa at all
        assert!(!remove_payload(true, &app, &ipa, bytes).unwrap());
        assert!(!remove_payload(false, &app, &ipa, bytes + 1).unwrap());
        assert!(!remove_payload(false, &app, &dir.join("none.ipa"), bytes).unwrap());
        assert!(app.is_dir(), "Payload stays when the .ipa is not proven whole");
        // an app folder that is not inside a `Payload` folder is never removed with its parent
        let loose = dir.join("Loose.app");
        std::fs::create_dir_all(&loose).unwrap();
        assert!(!remove_payload(false, &loose, &ipa, bytes).unwrap() && loose.is_dir());
        // whole: Payload goes, the .ipa unzips
        assert!(remove_payload(false, &app, &ipa, bytes).unwrap());
        assert!(!dir.join("Payload").exists() && ipa.is_file());
        assert!(tool(Command::new("unzip").arg("-tq").arg(&ipa)).contains("No errors detected"));
        // a failed write (an unreadable file in the app): the previous .ipa is intact, no .part is left
        let app = stand_in(&dir);
        let before = std::fs::read(&ipa).unwrap();
        let secret = app.join("standin_data").join("secret.bin");
        std::fs::write(&secret, b"x").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::File::open(&secret).is_err() {
            assert!(write_ipa(&app, &ipa).is_err());
            assert_eq!(std::fs::read(&ipa).unwrap(), before, "the previous .ipa is untouched");
            assert!(!dir.join("out.ipa.part").exists(), "no partial .ipa is left");
            assert!(app.is_dir(), "Payload is untouched by a failed write");
        }
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o644)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `build.json` names the app inside the `.ipa` once `Payload/` is gone.
    #[test]
    fn build_json_names_the_app_inside_the_ipa_when_payload_is_removed() {
        let info = AppInfo { exe: "t", bundle_id: "com.nxrs.t0", display: "T", version: "1.0" };
        let app = Path::new("/out/Payload/t.app");
        let ipa = Path::new("/out/t.ipa");
        let j = |kept| {
            serde_json::from_str::<serde_json::Value>(&build_json_with(
                Target::Device, &info, app, Some(ipa), &[], None, kept,
            ))
            .unwrap()
        };
        assert_eq!(j(true)["app"], "/out/Payload/t.app");
        assert_eq!(j(true)["app_kept"], true);
        assert_eq!(j(false)["app"], "Payload/t.app");
        assert_eq!(j(false)["app_kept"], false);
        assert!(j(false)["ipa"].as_str().unwrap().ends_with("t.ipa"));
    }

    #[test]
    fn ios_ipa_is_a_zip_of_payload_with_modes_that_unzip_reads_back() {
        let dir = std::env::temp_dir().join(format!("nxrs-ipa-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = stand_in(&dir);
        std::fs::write(app.join("Info.plist"), "x").unwrap();
        let ipa = dir.join("out.ipa");
        write_ipa(&app, &ipa).unwrap();
        assert!(tool(Command::new("unzip").arg("-tq").arg(&ipa)).contains("No errors detected"));
        let list = tool(Command::new("zipinfo").arg(&ipa));
        let line = |name: &str| {
            list.lines()
                .find(|l| l.ends_with(name))
                .unwrap_or_else(|| panic!("{name} is not in the archive:\n{list}"))
                .to_string()
        };
        assert!(
            line("Payload/Stand In.app/standin").starts_with("-rwxr-xr-x"),
            "the executable keeps its x bit"
        );
        assert!(line("Payload/Stand In.app/Info.plist").starts_with("-rw-"));
        assert!(line("Payload/Stand In.app/standin_data/romfs/").starts_with("drwxr-xr-x"));
        let a = line("Payload/Stand In.app/standin_data/romfs/a.bin");
        assert!(
            a.contains("300000") && a.contains("defN"),
            "deflated, its size kept: {a}"
        );
        // the bytes come back
        let back = dir.join("back");
        assert!(Command::new("unzip")
            .arg("-q")
            .arg(&ipa)
            .arg("-d")
            .arg(&back)
            .status()
            .unwrap()
            .success());
        assert_eq!(
            std::fs::read(back.join("Payload/Stand In.app/standin_data/romfs/a.bin")).unwrap(),
            vec![7u8; 300_000]
        );
        assert_eq!(
            std::fs::read(back.join("Payload/Stand In.app/standin")).unwrap(),
            std::fs::read(app.join("standin")).unwrap()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What a title's build adds to the probe's: its bundle id from its title id, its code libraries under
    /// `Frameworks` (as the module table inside the data folder and as a signer see them), and `build.json`.
    #[test]
    fn a_titles_app_names_its_id_its_libraries_and_what_was_built() {
        assert_eq!(title_bundle_id(0x0100_EA80_032E_A000), "com.nxrs.t0100ea80032ea000");
        assert_eq!(title_bundle_id(0), "com.nxrs.t0000000000000000");
        let libs = library_paths(["main", "sdk"]);
        assert_eq!(libs, ["Frameworks/main.dylib", "Frameworks/sdk.dylib"]);
        // the table's folder is `<app>/<name>_data`: one level up is the app, where `Frameworks` is
        assert_eq!(
            std::path::Path::new("X.app/x_data").join(CODE_FOLDER).join("main.dylib").components().count(),
            5
        );
        assert!(CODE_FOLDER.starts_with("../") && CODE_FOLDER.ends_with("Frameworks"));

        let dir = std::env::temp_dir().join(format!("nxrs-buildjson-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ipa = dir.join("t.ipa");
        std::fs::write(&ipa, [0u8; 1234]).unwrap();
        let info = AppInfo {
            exe: "Title 0100EA80032EA000v0",
            bundle_id: &title_bundle_id(0x0100_EA80_032E_A000),
            display: "A Title",
            version: "1.0.2",
        };
        let app = dir.join("Payload/t.app");
        let read = |s: String| serde_json::from_str::<serde_json::Value>(&s).unwrap();
        // a device build, unsigned: the .ipa and its size, the memory entitlement, no identity
        let j = read(build_json(Target::Device, &info, &app, Some(&ipa), &libs, None));
        assert_eq!(j["target"], "ios");
        assert_eq!(j["triple"], Target::Device.triple());
        assert_eq!(j["minimum_ios"], IOS_MIN);
        assert_eq!(j["bundle_id"], "com.nxrs.t0100ea80032ea000");
        assert_eq!((&j["name"], &j["version"]), (&"A Title".into(), &"1.0.2".into()));
        assert_eq!(j["executable"], "Title 0100EA80032EA000v0");
        assert_eq!(j["data"], "Title 0100EA80032EA000v0_data");
        assert_eq!(j["code_libraries"], serde_json::json!(["Frameworks/main.dylib", "Frameworks/sdk.dylib"]));
        assert_eq!(j["signature"], "ad-hoc (no identity)");
        assert_eq!(j["entitlements"], serde_json::json!([ENTITLEMENT_MEMORY]));
        assert_eq!(j["ipa_bytes"], 1234);
        assert!(j["ipa"].as_str().unwrap().ends_with("t.ipa"));
        // a 64-bit title (no code libraries) also asks for the address space its guest window leaves too little of
        let j = read(build_json(Target::Device, &info, &app, Some(&ipa), &[], None));
        assert_eq!(j["entitlements"], serde_json::json!([ENTITLEMENT_MEMORY, ENTITLEMENT_ADDRESSES]));
        // a simulator app: no .ipa, no entitlement
        let j = read(build_json(Target::Sim, &info, &app, None, &libs, None));
        assert_eq!(j["target"], "ios-sim");
        assert!(j["ipa"].is_null() && j["ipa_bytes"].is_null());
        assert_eq!(j["entitlements"], serde_json::json!([]));
        // a signed device build names who signed it; its entitlements are its profile's, not listed here
        let signed = Signed {
            sha1: "0123456789ABCDEF0123456789ABCDEF01234567".into(),
            team_id: "TEAM000000".into(),
            team_name: "A Team".into(),
            profile: dir.join("a.mobileprovision"),
        };
        let j = read(build_json(Target::Device, &info, &app, Some(&ipa), &libs, Some(&signed)));
        assert_eq!(j["signature"]["identity"], "0123456789ABCDEF0123456789ABCDEF01234567");
        assert_eq!(j["signature"]["teamId"], "TEAM000000");
        assert_eq!(j["signature"]["teamName"], "A Team");
        assert!(j["signature"]["profile"].as_str().unwrap().ends_with("a.mobileprovision"));
        assert_eq!(j["entitlements"], serde_json::json!([]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The icon: the plist names the two loose files by their stems, for the phone and for the iPad, only when
    /// the bundle has them; `add_icon` makes them at 120 and 152 pixels from the title's picture, and a bundle
    /// finished after it carries the keys.
    #[test]
    fn the_icon_keys_name_the_files_add_icon_writes() {
        let info = AppInfo {
            exe: "standin",
            bundle_id: "com.nxrs.standin",
            display: "Stand In",
            version: "1.0",
        };
        let none = info_plist_with(Target::Device, &info, false);
        assert!(!none.contains("CFBundleIcons"));
        assert_eq!(none, info_plist(Target::Device, &info));
        let with = info_plist_with(Target::Device, &info, true);
        for key in ["<key>CFBundleIcons</key>", "<key>CFBundleIcons~ipad</key>", "CFBundlePrimaryIcon", "CFBundleIconFiles"] {
            assert!(with.contains(key), "{key}");
        }
        assert!(with.contains("<string>AppIcon60x60</string>") && with.contains("<string>AppIcon76x76</string>"));
        // the files' names are the stems with UIKit's suffixes, and the sizes are twice the points
        assert_eq!(ICONS.len(), 2);
        assert_eq!(ICONS[0], ("AppIcon60x60", "AppIcon60x60@2x.png", 120));
        assert_eq!(ICONS[1], ("AppIcon76x76", "AppIcon76x76@2x~ipad.png", 152));
        for (stem, file, _) in ICONS {
            assert!(file.starts_with(stem));
        }
        // no picture: no icon, and nothing written
        let dir = std::env::temp_dir().join(format!("nxrs-icon-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!add_icon(&dir, &dir.join("missing.dat")).unwrap());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        #[cfg(target_os = "macos")]
        {
            // a picture of the repository's stands in for a title's (sips reads the content, not the name)
            let picture = dir.join("icon_AmericanEnglish.dat");
            std::fs::copy(
                concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/images/dialogs/about.png"),
                &picture,
            )
            .unwrap();
            let app = stand_in(&dir);
            assert!(add_icon(&app, &picture).unwrap());
            for (_, file, px) in ICONS {
                let out = tool(
                    Command::new("sips")
                        .args(["-g", "pixelWidth", "-g", "pixelHeight", "-g", "format"])
                        .arg(app.join(file)),
                );
                assert!(out.contains(&format!("pixelWidth: {px}")), "{file}: {out}");
                assert!(out.contains(&format!("pixelHeight: {px}")), "{file}: {out}");
                assert!(out.contains("format: png"), "{file}: {out}");
            }
            finish_app(Target::Device, &app, &info, &[ENTITLEMENT_MEMORY]).unwrap();
            let plist = std::fs::read_to_string(app.join("Info.plist")).unwrap();
            assert!(plist.contains("<key>CFBundleIcons~ipad</key>"));
            let lint = tool(Command::new("plutil").arg("-lint").arg(app.join("Info.plist")));
            assert!(lint.contains("OK"), "{lint}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The bundle id's prefix is one option: the default without it, the given one under every title's id, and a
    /// prefix a bundle id cannot have refused by name.
    #[test]
    fn the_bundle_prefix_is_an_option_with_a_default() {
        assert_eq!(bundle_prefix(None).unwrap(), "com.nxrs");
        assert_eq!(bundle_prefix(Some("  ")).unwrap(), BUNDLE_PREFIX);
        assert_eq!(bundle_prefix(Some("org.example.games-2")).unwrap(), "org.example.games-2");
        assert_eq!(
            title_bundle_id_under(&bundle_prefix(Some("org.example")).unwrap(), 0x0100_EA80_032E_A000),
            "org.example.t0100ea80032ea000"
        );
        assert_eq!(title_bundle_id(7), title_bundle_id_under(BUNDLE_PREFIX, 7));
        for bad in ["com..nxrs", ".com", "com.", "com.nx rs", "com.nxrs/x", "com.*", "com.ñ"] {
            let e = bundle_prefix(Some(bad)).unwrap_err();
            assert!(e.starts_with(&format!("--bundle-prefix {bad}: a bundle id's prefix is labels")), "{e}");
        }
    }

    /// `--sign <fingerprint>` is refused by name unless the build is an iOS device build; `none` asks for nothing.
    #[test]
    fn sign_with_an_identity_is_for_a_device_build_only() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert!(sign_goes_with(Some(sha), Some("ios")).is_ok());
        for target in [None, Some("web"), Some("ios-sim")] {
            let e = sign_goes_with(Some(sha), target).unwrap_err();
            assert!(e.contains("--sign") && e.contains(sha), "{e}");
            assert!(e.contains("--target ios"), "{e}");
        }
        assert!(sign_goes_with(Some(sha), None).unwrap_err().contains("without --target ios"));
        assert!(sign_goes_with(Some(sha), Some("ios-sim")).unwrap_err().contains("ad-hoc"));
        for target in [None, Some("web"), Some("ios-sim"), Some("ios")] {
            assert!(sign_goes_with(None, target).is_ok());
            assert!(sign_goes_with(Some("none"), target).is_ok());
            assert!(sign_goes_with(Some("NONE"), target).is_ok());
        }
    }

    #[test]
    fn ios_targets_name_their_triples_and_sdks() {
        assert_eq!(Target::parse("ios"), Some(Target::Device));
        assert_eq!(Target::parse("ios-sim"), Some(Target::Sim));
        assert_eq!(Target::parse("web"), None);
        assert_eq!(Target::Device.triple(), format!("arm64-apple-ios{IOS_MIN}"));
        assert_eq!(
            Target::Sim.triple(),
            format!("arm64-apple-ios{IOS_MIN}-simulator")
        );
        assert_eq!(Target::Device.triple(), "arm64-apple-ios17.0");
        assert_eq!(Target::Sim.triple(), "arm64-apple-ios17.0-simulator");
        assert_eq!(
            (Target::Sim.sdk(), Target::Sim.rust()),
            ("iphonesimulator", "aarch64-apple-ios-sim")
        );
        let sim = info_plist(
            Target::Sim,
            &AppInfo {
                exe: "e",
                bundle_id: "b",
                display: "d",
                version: "1",
            },
        );
        assert!(sim.contains("iPhoneSimulator") && !sim.contains("UIRequiredDeviceCapabilities"));
    }
}
