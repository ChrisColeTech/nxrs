//! Everything that touches the disk, other processes or the OS. The model decides; these read, write,
//! spawn and watch.
pub mod artwork_decode;
pub mod artwork_store;
pub mod browser;
pub mod build_facts;
pub mod build_move;
pub mod build_paths;
pub mod data_dir;
pub mod dlc_files;
pub mod files;
pub mod font_files;
pub mod gpu_log;
pub mod ini_file;
pub mod ios_folders;
pub mod ios_identities;
pub mod jobs;
pub mod kept_saves;
pub mod keys;
pub mod legacy;
pub mod library_file;
pub mod library_ops;
pub mod markers;
pub mod pad_bridge;
pub mod pickers;
pub mod piped_run;
pub mod platform;
pub mod programs;
pub mod psxrs;
pub mod psxrs_source;
pub mod run;
pub mod save_home;
pub mod shell_open;
pub mod source_card;
pub mod sources;
pub mod startup_log;
pub mod toolchain;
pub mod update_files;
pub mod web_file;
pub mod web_import;
pub mod web_reply;
pub mod web_route;
pub mod web_serve;
pub mod web_xlate;

#[cfg(test)]
mod dlc_tests;
#[cfg(test)]
mod ini_tests;
#[cfg(test)]
mod library_tests;
#[cfg(test)]
mod save_home_tests;
#[cfg(test)]
mod services_tests;
#[cfg(test)]
mod smdh_tests;
#[cfg(test)]
mod sources3ds_tests;
#[cfg(test)]
mod sources_tests;
