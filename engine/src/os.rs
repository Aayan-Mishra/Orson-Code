//! What differs between operating systems. Nothing else in Orson should have to ask which one it's on.

#[cfg(unix)]
#[path = "os/unix.rs"]
mod imp;
#[cfg(windows)]
#[path = "os/windows.rs"]
mod imp;
#[cfg(windows)]
#[path = "os/fence.rs"]
pub mod fence;

pub use imp::*;
use std::path::{Path, PathBuf};

/// The user's home folder. Empty if there's no telling.
pub fn home() -> PathBuf { std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default() }
/// What someone means by a path that may start with ~.
pub fn expand(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', std::path::MAIN_SEPARATOR]) => home().join(rest.trim_start_matches(['/', std::path::MAIN_SEPARATOR])),
        _ => path.into(),
    }
}
/// Where something really is, or the way it was given if it isn't anywhere.
pub fn real_or(p: &Path) -> PathBuf { real(p).unwrap_or_else(|_| p.to_path_buf()) }
