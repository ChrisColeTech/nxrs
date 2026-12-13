//! The loader of a native build on disk, and the folder its build belongs to: on macOS the loader
//! lives inside a `<name>.app` bundle, elsewhere directly in the build folder.

#[cfg(target_os = "macos")]
use super::files::{is_dir, list};
#[cfg(target_os = "macos")]
use crate::constants::engine as e;
use crate::model::path_text::parent;
#[cfg(target_os = "macos")]
use crate::model::path_text::{ends_with_ci, file_name, join};

/// A nested legacy helper and any displaced or in-progress generation must
/// never be imported as independent games, even when explicitly selected.
pub fn public_loader(path: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        let Ok(loader) = std::fs::canonicalize(path) else {
            return false;
        };
        let mut apps = 0;
        for part in loader.ancestors().skip(1).filter_map(|p| p.file_name()) {
            let name = part.to_string_lossy();
            if name.eq_ignore_ascii_case(e::PROGRAM_STORE) {
                return false;
            }
            if ends_with_ci(&name, e::BUNDLE_SUFFIX) {
                apps += 1;
                if apps > 1 {
                    return false;
                }
                let stem = &name[..name.len() - e::BUNDLE_SUFFIX.len()];
                if loader.file_name().and_then(|n| n.to_str()) != Some(stem) {
                    return false;
                }
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = path;
    true
}

/// The loader inside a `.app` bundle, when `path` is one (macOS).
#[cfg(target_os = "macos")]
pub fn loader_in_app(path: &str) -> Option<String> {
    if !is_dir(path) || !ends_with_ci(path, e::BUNDLE_SUFFIX) {
        return None;
    }
    let name = file_name(path);
    let stem = &name[..name.len() - e::BUNDLE_SUFFIX.len()];
    Some(join(&join(path, e::BUNDLE_EXECUTABLE_DIR), stem))
}
#[cfg(not(target_os = "macos"))]
pub fn loader_in_app(_path: &str) -> Option<String> {
    None
}

/// The build folder a loader belongs to: the one holding its `.app` on macOS, else its own folder.
pub fn build_dir_of(loader: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        let macos = parent(loader);
        let contents = parent(&macos);
        let bundle = parent(&contents);
        if file_name(&macos) == e::BUNDLE_MACOS_DIR
            && file_name(&contents) == e::BUNDLE_CONTENTS
            && ends_with_ci(&bundle, e::BUNDLE_SUFFIX)
        {
            return parent(&bundle);
        }
    }
    parent(loader)
}

/// The loaders of every `.app` bundle directly in `dir` (macOS).
#[cfg(target_os = "macos")]
pub fn app_loaders(dir: &str) -> Vec<String> {
    list(dir)
        .into_iter()
        .filter(|(name, is_dir)| *is_dir && ends_with_ci(name, e::BUNDLE_SUFFIX))
        .filter_map(|(name, _)| loader_in_app(&join(dir, &name)))
        .collect()
}
