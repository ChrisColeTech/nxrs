//! Discover all programs and verify their identity before the first output write.
use crate::pipeline::{self, BuildArgs, Built, Product};
use crate::{cheats, Out};
use anyhow::{bail, ensure, Context, Result};
use std::path::{Path, PathBuf};
use translator::package::{self, Applied, Game, OpenOptions};

#[cfg(target_os = "macos")]
mod mac;

struct Program {
    index: u64,
    game: Game,
    args: BuildArgs,
}

fn indices(args: &BuildArgs, chosen: Option<u32>) -> Result<Option<Vec<u64>>> {
    if !args.input.exists() || pipeline::is_3ds(&args.input)? {
        return Ok(None);
    }
    if let Some(i) = chosen {
        return Ok(Some(vec![u64::from(i)]));
    }
    if let Ok(index) = std::env::var("NXRS_PROGRAM_INDEX") {
        if !index.trim().is_empty() {
            return Ok(Some(vec![index.trim().parse().context("invalid NXRS_PROGRAM_INDEX")?]));
        }
    }
    let indices = package::program_indices(&args.input, args.keys.as_deref())
        .context("Cannot load the game")?;
    ensure!(!indices.is_empty(), "Cannot load the game: no Program NCA");
    Ok(Some(indices))
}

fn validate(base: u64, index: u64, game: &Game, update: &Applied, version: Option<u32>) -> Result<()> {
    ensure!(base != 0 && base & 0x1fff == 0 && index <= 255, "invalid application or program index");
    let expected = base + index;
    let npdm = game.exefs.files.get("main.npdm").context("missing main.npdm")?;
    ensure!(
        game.exefs.title_id == Some(expected) && cheats::program_id(npdm) == Some(expected),
        "Program NCA and NPDM must both identify {expected:016x}"
    );
    ensure!(game.exefs.main_build_id().is_some_and(|id| !id.is_empty()), "missing main build ID");
    ensure!(&game.applied == update && game.exefs.version == version,
        "inconsistent update across programs; rebuild with one complete version");
    Ok(())
}

/// Accept legacy nested builds and flat siblings. A missing sibling has no seeds;
/// a mismatched one must not be used even if its folder has the expected name.
fn shader_source(from: &Path, index: u64, game: &Game) -> Result<Option<PathBuf>> {
    let src = if index == 0 {
        from.to_owned()
    } else {
        let stem = from.file_name().and_then(|s| s.to_str()).and_then(|n| n.strip_suffix("_data"))
            .context("multi-program shader source must be a program 0 data folder")?;
        let name = format!("{stem}_p{index}");
        let flat = from.with_file_name(format!("{name}_data"));
        let nested = from.with_file_name(format!("{name}.app")).join("Contents/MacOS")
            .join(format!("{name}_data"));
        match (flat.try_exists()?, nested.try_exists()?) {
            (true, false) => flat,
            (false, true) => nested,
            (false, false) => return Ok(None),
            (true, true) => bail!("ambiguous shader sources for program {index}"),
        }
    };
    let exefs = src.join("exefs");
    let npdm = std::fs::read(exefs.join("main.npdm"))?;
    let main = std::fs::read(exefs.join("main"))?;
    ensure!(cheats::program_id(&npdm) == game.exefs.title_id
        && package::nso_build_id(&main) == game.exefs.main_build_id(),
        "shader source {} does not match program {index}", src.display());
    Ok(Some(src))
}

fn plan(args: &BuildArgs, indices: &[u64]) -> Result<Vec<Program>> {
    ensure!(indices.first() == Some(&0) && indices.windows(2).all(|p| p[0] < p[1]),
        "expected distinct ordered programs including program 0");
    let opts = OpenOptions { keys: args.keys.clone(), update: args.update.clone() };
    let mut programs: Vec<Program> = Vec::new();
    for &index in indices {
        let game = package::open_program(&args.input, &opts, index)
            .with_context(|| format!("Cannot load program {index}"))?;
        let first = programs.first().map(|p| &p.game).unwrap_or(&game);
        let base = first.exefs.title_id.context("application has no program ID")?;
        validate(base, index, &game, &first.applied, first.exefs.version)
            .with_context(|| format!("program {index}"))?;
        let name = match programs.first() {
            None => {
                let title = args.name.clone().or_else(|| {
                    game.exefs.files.get("main.npdm").and_then(|v| pipeline::npdm_name(v))
                }).unwrap_or_else(|| pipeline::source_name(&args.input));
                pipeline::output_name(&title)
            }
            Some(first) => format!("{}_p{index}", first.args.name.as_deref().context("no base name")?),
        };
        let shaders_from = match &args.shaders_from {
            Some(from) => shader_source(from, index, &game)?,
            None => None,
        };
        let args = BuildArgs { name: Some(name), shaders_from, ..args.clone() };
        programs.push(Program { index, game, args });
    }
    Ok(programs)
}

/// The caller owns a private generation root. The result is available only
/// after every guest's link, asset writer and identity check succeeded.
#[cfg_attr(not(test), allow(dead_code))]
fn prepare(
    programs: &[Program],
    root: &Path,
    mut compile: impl FnMut(&BuildArgs, &Game, Product) -> Result<Built>,
) -> Result<Vec<Built>> {
    let mut artifacts = Vec::new();
    for p in programs {
        let mut args = p.args.clone();
        args.outdir = Some(root.to_owned());
        let stem = args.name.as_deref().context("missing program name")?;
        let built = compile(&args, &p.game, Product::Stage)
            .with_context(|| format!("program {}", p.index))?;
        ensure!(built.data == root.join(format!("{stem}_data")), "wrong data root for {stem}");
        verify_code(&p.game, &built.data)?;
        artifacts.push(built);
    }
    Ok(artifacts)
}

fn verify_code(game: &Game, data: &Path) -> Result<()> {
    let files = data.join("exefs");
    let count = std::fs::read_dir(&files)?.collect::<std::io::Result<Vec<_>>>()?.len();
    ensure!(count == game.exefs.files.len(), "unexpected ExeFS inventory: {}", files.display());
    for (name, bytes) in &game.exefs.files {
        ensure!(package::safe_exefs_name(name), "invalid ExeFS name {name}");
        let expected = translator::loader::nso::for_runtime(bytes).map_err(anyhow::Error::msg)?;
        ensure!(std::fs::read(files.join(name))? == expected.as_ref(), "stale ExeFS: {}/{name}", files.display());
    }
    if let Some(control) = game.control.get("control.nacp") {
        ensure!(std::fs::read(data.join("control.nacp"))? == *control, "stale control.nacp");
    }
    Ok(())
}

pub fn build(args: &BuildArgs, chosen: Option<u32>, out: &Out) -> Result<Built> {
    let Some(indices) = indices(args, chosen)? else {
        return pipeline::build(args, out, None, Product::Standalone);
    };
    if let [index] = indices.as_slice() {
        let opts = OpenOptions { keys: args.keys.clone(), update: args.update.clone() };
        let game = package::open_program(&args.input, &opts, *index)
            .context("Cannot load the game")?;
        return pipeline::build(args, out, Some(&game), Product::Standalone);
    }
    let mut programs = plan(args, &indices)?;
    #[cfg(target_os = "macos")]
    if !args.web && args.ios.is_none() && !args.no_build {
        return mac::build(&programs, out);
    }
    // Single-program writers retain their layout until the application finalizer is installed.
    let (first, others) = programs.split_first_mut().context("no program 0")?;
    let built = pipeline::build(&first.args, out, Some(&first.game), Product::Standalone)?;
    for p in others {
        out.say(&format!("Program {} of {} (started by the game with oe::ExecuteProgram)",
                         p.index, indices.len()));
        p.args.outdir = built.exe.parent().map(Path::to_path_buf);
        pipeline::build(&p.args, out, Some(&p.game), Product::Standalone)
            .with_context(|| format!("program {}", p.index))?;
    }
    Ok(built)
}

#[cfg(test)]
mod tests {
    use super::*;
    use package::{ExeFs, RomFs, SourceKind};

    const BASE: u64 = 0x0100_0010_0000_2000;

    fn fixture(index: u64) -> Program {
        let mut main = vec![0; 0x60];
        main[..4].copy_from_slice(b"NSO0");
        main[64] = 1 + index as u8;
        let mut npdm = vec![0; 0x98];
        npdm[..4].copy_from_slice(b"META");
        npdm[0x70] = 0x80;
        npdm[0x80..0x84].copy_from_slice(b"ACI0");
        npdm[0x90..].copy_from_slice(&(BASE + index).to_le_bytes());
        let game = Game {
            kind: SourceKind::Nsp,
            path: "input.nsp".into(),
            exefs: ExeFs {
                kind: SourceKind::Nsp, title_id: Some(BASE + index), version: Some(0),
                files: [("main".into(), main), ("main.npdm".into(), npdm)].into(),
            },
            romfs: RomFs::empty("test".into()).into(),
            display_version: None, control: Default::default(), addons: vec![],
            applied: Applied::None, marker: ("", String::new()),
        };
        let name = if index == 0 { "Game".into() } else { format!("Game_p{index}") };
        Program { index, game, args: BuildArgs { name: Some(name), ..Default::default() } }
    }

    #[test]
    #[ignore = "read-only metadata check on owner's original SXSG NSP"]
    fn sxsg_source_programs() {
        let args = BuildArgs {
            input: std::env::var_os("SXSG_NSP").unwrap().into(),
            keys: Some(std::env::var_os("SXSG_KEYS").unwrap().into()),
            ..Default::default()
        };
        assert_eq!(indices(&args, Some(1)).unwrap(), Some(vec![1]));
        let all = indices(&args, None).unwrap().unwrap();
        assert_eq!(all, [0, 1]);
        let programs = plan(&args, &all).unwrap();
        for (p, expected) in programs.iter().zip([
            "29245e5bfa9bc355b168da16e9346b2ad8abc407",
            "cf18321e388fe490cdf35e548c70716f490c7f33",
        ]) {
            let ex = &p.game.exefs;
            assert_eq!(ex.title_id, Some(0x01005ea01c0fc000 + p.index));
            assert_eq!(ex.version, Some(0));
            assert_eq!(
                package::apple::save_owner(
                    &ex.files["main.npdm"], &p.game.control["control.nacp"], ex.title_id.unwrap()
                ).unwrap(),
                0x01005ea01c0fc000
            );
            assert_eq!(pipeline::npdm_is_32bit(&ex.files["main.npdm"]), Some(false));
            let id: String = ex.main_build_id().unwrap().iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(id, expected);
            assert_eq!(p.game.romfs.walk().len(), [831, 2972][p.index as usize]);
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "stream the owner's original NSP against W0 hashes, import state into a private fixture"]
    fn sxsg_legacy_proof() -> Result<()> {
        use sha2::{Digest, Sha256};
        use std::fs;
        use crate::program_state;
        let backup = PathBuf::from(std::env::var_os("SXSG_BACKUP").context("SXSG_BACKUP")?);
        let info: serde_json::Value = serde_json::from_slice(&fs::read(backup.join("inventory.json"))?)?;
        let output = Path::new(info["output"].as_str().context("missing output")?);
        let name = output.file_name().unwrap().to_str().unwrap();
        let records = info["records"][output.to_str().unwrap()].as_object().unwrap();
        let args = BuildArgs {
            input: std::env::var_os("SXSG_NSP").context("SXSG_NSP")?.into(),
            keys: Some(std::env::var_os("SXSG_KEYS").context("SXSG_KEYS")?.into()),
            name: Some(name.into()), ..Default::default()
        };
        let programs = plan(&args, &[0, 1])?;
        let scratch = std::env::temp_dir().canonicalize()?.join(format!("sxsg-state-{}", std::process::id()));
        fs::create_dir(&scratch)?;
        let mac = format!("{name}.app/Contents/MacOS");
        for p in programs {
            let stem = p.args.name.as_deref().unwrap();
            let parent = if p.index == 0 { mac.clone() } else { format!("{mac}/{stem}.app/Contents/MacOS") };
            let data = format!("{parent}/{stem}_data");
            verify_code(&p.game, &output.join(&data))?;
            let prefix = format!("{data}/romfs/");
            let files = p.game.romfs.walk();
            program_state::check_names(files.iter().map(|(n, _)| n.as_str()))?;
            assert_eq!(files.len(), records.iter().filter(|(n,r)| n.starts_with(&prefix) && r["sha256"].is_string()).count());
            let mut total = 0;
            for (path, size) in &files {
                let row = &records[&format!("{prefix}{path}")];
                assert_eq!(row["bytes"], *size, "{path}");
                let mut hash = Sha256::new();
                let mut pos = 0;
                while pos < *size {
                    let chunk = p.game.romfs.read(path, pos, 4 << 20)?;
                    ensure!(!chunk.is_empty(), "short read: {path}");
                    pos += chunk.len() as u64;
                    hash.update(chunk);
                }
                assert_eq!(row["sha256"], format!("{:x}", hash.finalize()), "{path}");
                total += pos;
            }
            let ex = &p.game.exefs;
            let id = ex.title_id.unwrap();
            let owner = package::apple::save_owner(&ex.files["main.npdm"], &p.game.control["control.nacp"], id)?;
            let build = package::apple::build_id(&ex.files["main"])?;
            let paths = package::apple::Paths::new(&scratch, &scratch.join("Caches"), id, owner, &build)?;
            for _ in 0..2 {
                program_state::migrate(output, name, stem, &paths)?;
            }
            for (file, dst) in [("pipeline-cache.bin", &paths.cache), ("astc_bc7.idx", &paths.cache),
                                ("astc_bc7.pack", &paths.cache), ("shader-variants.tsv", &paths.cache),
                                ("pipeline-keys.bin", &paths.state.join("pipelines"))] {
                let bytes = fs::read(dst.join(file))?;
                assert_eq!(records[&format!("{data}/{file}")]["sha256"], format!("{:x}", Sha256::digest(bytes)));
            }
            assert_eq!(fs::read(paths.state.join(format!("{stem}.ini")))?,
                       fs::read(backup.join(format!("legacy/{parent}/{stem}.ini")))?);
            println!("P{}: {} RomFS files, {total} bytes; code, control, INI and caches verified", p.index, files.len());
        }
        fs::remove_dir_all(scratch)?;
        Ok(())
    }

    #[test]
    fn identity_and_version_before_writes() {
        let mut p = fixture(2);
        assert!(validate(BASE, 2, &p.game, &Applied::None, Some(0)).is_ok());
        for (base, index) in [(BASE, 1), (BASE + 1, 1), (BASE + 0x2000, 2), (BASE, 256)] {
            assert!(validate(base, index, &p.game, &Applied::None, Some(0)).is_err());
        }
        assert!(validate(BASE, 2, &p.game, &Applied::Embedded, Some(0)).is_err());
        assert!(validate(BASE, 2, &p.game, &Applied::None, Some(1)).is_err());
        p.game.exefs.files.get_mut("main.npdm").unwrap()[0x90] = 0;
        assert!(validate(BASE, 2, &p.game, &Applied::None, Some(0)).is_err());
        for order in [vec![1], vec![0, 2, 2], vec![0, 2, 1]] {
            assert!(plan(&BuildArgs::default(), &order).is_err());
        }
    }

    #[test]
    fn staged_set_never_returns_a_partial_or_stale_program() {
        let root = std::env::temp_dir().join(format!("nxrs-stage-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let programs = [fixture(0), fixture(2)];
        let run = |fail, stale| prepare(&programs, &root, |args, game, product| {
            assert!(product == Product::Stage);
            let stem = args.name.as_ref().unwrap();
            let data = args.outdir.as_ref().unwrap().join(format!("{stem}_data"));
            if fail && stem == "Game_p2" {
                bail!("second link failed");
            }
            let files = data.join("exefs");
            std::fs::create_dir_all(&files)?;
            let source = if stale { &programs[0].game } else { game };
            for (k, v) in &source.exefs.files {
                std::fs::write(files.join(k), v)?;
            }
            Ok(Built { data, exe: root.join(stem), timings: vec![] })
        });
        assert!(run(true, false).is_err());
        let p0 = root.join("Game_data");
        assert_eq!(shader_source(&p0, 2, &programs[1].game).unwrap(), None);
        assert!(run(false, true).is_err());
        assert!(shader_source(&p0, 2, &programs[1].game).is_err());
        assert_eq!(run(false, false).unwrap().len(), 2);
        let other = root.join("Game_p2_data");
        let unexpected = other.join("exefs/subsdk0");
        std::fs::write(&unexpected, b"old module").unwrap();
        assert!(run(false, false).is_err());
        std::fs::remove_file(unexpected).unwrap();
        assert_eq!(shader_source(&p0, 2, &programs[1].game).unwrap(), Some(other.clone()));
        let parent = root.join("Game_p2.app/Contents/MacOS");
        std::fs::create_dir_all(&parent).unwrap();
        let nested = parent.join("Game_p2_data");
        std::fs::rename(other, &nested).unwrap();
        assert_eq!(shader_source(&p0, 2, &programs[1].game).unwrap(), Some(nested));
        std::fs::remove_dir_all(root).unwrap();
    }
}
