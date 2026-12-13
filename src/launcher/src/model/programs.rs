//! Derived build facts, refreshed by services on load, import and publication.
use super::game::Game;
use super::path_text::join;
use crate::constants::engine as e;

#[derive(Clone, Debug, PartialEq)]
pub struct Programs {
    pub state: String,
    pub generation: String,
    pub caches: Vec<String>,
    pub loaders: Vec<String>,
}

impl Game {
    pub fn runtime_log(&self) -> String {
        let dir = self.programs.as_ref().map_or(&self.build_dir, |p| &p.state);
        join(dir, &format!("{}.log", self.output_name))
    }

    pub fn resources(&self) -> String {
        let bundle = join(&self.build_dir, &format!("{}.app", self.output_name));
        join(&bundle, e::PROGRAM_RESOURCES)
    }

    pub fn resource_dir(&self) -> String {
        if self.programs.is_some() {
            self.resources()
        } else {
            self.run_dir()
        }
    }

    pub fn state_dir(&self) -> String {
        self.programs
            .as_ref()
            .map_or_else(|| self.run_dir(), |p| p.state.clone())
    }

    pub fn content_dir(&self) -> String {
        self.programs
            .as_ref()
            .map_or_else(|| self.data_dir(), |p| join(&p.state, e::PROGRAM_CONTENT))
    }

    pub fn program_cache(&self, cache: &str) -> String {
        let store = join(&self.build_dir, e::PROGRAM_STORE);
        self.programs
            .as_ref()
            .map_or_else(String::new, |p| join(&join(&store, &p.generation), cache))
    }

    #[cfg(target_os = "macos")]
    pub fn flat_executable(&self) -> String {
        join(&self.build_dir, &self.output_name)
    }
}
