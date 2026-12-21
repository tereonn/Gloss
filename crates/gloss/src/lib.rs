//! Keeps a reviewer's comments on an agent's work outside the sources: what the programs of gloss
//! are made of.

pub mod acp;
pub(crate) mod agent;
pub(crate) mod carry;
pub mod deps;
pub(crate) mod dialog;
pub mod diff;
pub(crate) mod follow;
pub mod gui;
pub(crate) mod hook;
pub(crate) mod init;
pub(crate) mod log;
pub mod manager;
pub mod news;
pub mod parser;
pub mod path;
pub mod project;
pub(crate) mod reconcile;
pub(crate) mod record;
pub mod release;
pub(crate) mod remove;
pub(crate) mod report_once;
pub mod review;
pub mod router;
pub mod rules;
pub mod syntax;
pub mod target;
pub mod text;
pub(crate) mod tour;
pub(crate) mod turn;
pub(crate) mod update;

/// Is the name of the program, by which the person and the hooks run it.
pub(crate) const PROGRAM: &str = "gloss";

/// Is the directory of the cache of gloss in the home directory. It is not `.gloss`: that one
/// would make the home directory a connected project.
const CACHE_DIR: &str = if cfg!(windows) {
    "AppData/Local/gloss"
} else {
    ".cache/gloss"
};

/// Returns the directory of the cache of gloss, which outlives a run: the latest release, the
/// log of the window; `None` when the home directory is not known.
pub(crate) fn cache_dir(fs: &impl deps::fs::Fs) -> Option<std::path::PathBuf> {
    Some(fs.home_dir().ok()?.join(CACHE_DIR))
}
