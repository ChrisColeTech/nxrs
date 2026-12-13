//! Read the signed layout as facts, not paths supplied by the manifest.
use super::files::{is_file, read_text};
use super::{data_dir, kept_saves};
use crate::constants::engine as e;
use crate::model::game::Game;
use crate::model::path_text::join;
use crate::model::programs::Programs;
use serde_json::Value;

fn hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read(g: &Game) -> Option<Programs> {
    let resources = g.resources();
    let text = read_text(&join(&resources, e::PROGRAM_MANIFEST))?;
    let m: Value = serde_json::from_str(&text).ok()?;
    let generation = m["generation"].as_str()?;
    let id = m["application"].as_str()?;
    let base = u64::from_str_radix(id, 16).ok()?;
    let name = &g.output_name;
    if m["format"] != 1
        || m["name"] != *name
        || !hex(id, 16)
        || base & 8191 != 0
        || !hex(generation, 32)
        || name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_ ".contains(&b))
    {
        return None;
    }
    let mut facts = Programs {
        generation: generation.into(),
        state: join(&join(&data_dir::data_dir(), e::GAMES_FOLDER), id),
        loaders: vec![],
        caches: vec![],
    };
    let mut prev = None;
    for row in m["programs"].as_array()? {
        let i = row["index"].as_u64()?;
        if i > 255 || prev.map_or(i != 0, |j| i <= j) {
            return None;
        }
        prev = Some(i);
        let stem = if i == 0 {
            name.clone()
        } else {
            format!("{name}_p{i}")
        };
        let code = format!("{stem}{}", e::MODULE_SUFFIX);
        let folder = format!("{stem}_data");
        let data = join(&resources, &folder);
        let cache = row["cache"].as_str()?;
        let suffix = cache.strip_prefix(&format!("{stem}{}", e::BUILD_FOLDER_SUFFIX))?;
        let pid = format!("{:016x}", base + i);
        if !(suffix.is_empty()
            || suffix == "_base"
            || suffix
                .strip_prefix("_v")
                .is_some_and(|v| v.parse::<u32>().is_ok()))
            || row["id"] != pid
            || row["loader"] != stem
            || row["code"] != code
            || row["data"] != folder
            || kept_saves::title_id(&data)? != pid
            || read_text(&join(&data, "generation"))? != generation
            || !is_file(&join(&g.run_dir(), &stem))
            || !is_file(&join(&g.run_dir(), &code))
            || (i == 0 && row["saveOwner"] != id)
        {
            return None;
        }
        facts.caches.push(cache.into());
        facts.loaders.push(stem);
    }
    (facts.loaders.len() >= 2).then_some(facts)
}

pub fn refresh(game: &mut Game) {
    game.programs = None;
    if cfg!(target_os = "macos") && game.nxrs() && !game.build_dir.is_empty() {
        game.programs = read(game);
    }
}

pub fn protected(game: &Game) -> bool {
    cfg!(target_os = "macos")
        && game.nxrs()
        && !game.build_dir.is_empty()
        && (game.programs.is_some()
            || super::files::exists(&join(&game.build_dir, e::PROGRAM_STORE))
            || super::files::exists(&join(&game.resources(), e::PROGRAM_MANIFEST))
            || super::files::list(&game.run_dir())
                .iter()
                .any(|(n, _)| n.ends_with(".app")))
}

#[cfg(all(test, target_os = "macos"))]
#[path = "programs_tests.rs"]
mod tests;
