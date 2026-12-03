//! The `icon` query (contract v2): a Switch package's card for the launcher when the game is added.
//! The launcher cannot decrypt a package (it never links an engine crate), so it asks nxrs-build,
//! which opens the package as a build does (with the keys) and reads its control files only.

use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use translator::package::{self, OpenOptions};

/// `nxrs-build icon <package> --out <file> [--keys <prod.keys>]`: the control icon a build stages
/// (`icon_AmericanEnglish.dat`, else the first `icon_*`; a JPEG) written to `out`, and the title
/// from `control.nacp`. Prints `ICON\t<out>`, then `TITLE\t<title>` when the NACP names one. A
/// package without an icon, or one that cannot be opened (no keys), is an error.
pub fn icon(input: &Path, out: &Path, keys: Option<PathBuf>) -> Result<()> {
    if !input.exists() {
        return Err(anyhow!(
            "Cannot load the game: {} does not exist",
            input.display()
        ));
    }
    let opts = OpenOptions {
        keys,
        ..OpenOptions::default()
    };
    let control =
        package::open_control(input, &opts).map_err(|e| anyhow!("Cannot load the game: {e}"))?;
    let icon = package::control_icon(&control)
        .ok_or_else(|| anyhow!("{} carries no control icon", input.display()))?;
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(out, icon).with_context(|| format!("writing {}", out.display()))?;
    crate::out::line(&format!("ICON\t{}", out.display()));
    if let Some(title) = control
        .get("control.nacp")
        .and_then(|n| package::nacp_title(n))
    {
        crate::out::line(&format!("TITLE\t{title}"));
    }
    Ok(())
}
