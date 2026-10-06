//! The connector's launch identity never follows editor or session cwd changes.
use std::path::PathBuf;
use std::sync::OnceLock;

pub fn project_dir() -> std::io::Result<PathBuf> {
    static LAUNCH: OnceLock<Option<PathBuf>> = OnceLock::new();
    LAUNCH
        .get_or_init(|| std::env::current_dir().ok())
        .clone()
        .ok_or_else(|| std::io::Error::other("launch directory is unavailable"))
}
