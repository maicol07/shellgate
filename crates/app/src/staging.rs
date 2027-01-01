//! Where the copies of files for other programs are.

use std::{path::PathBuf, time::Duration};

use tempfile::TempDir;

fn staging() -> PathBuf {
    std::env::temp_dir().join("shellgate")
}

pub fn staging_dir() -> std::io::Result<TempDir> {
    std::fs::create_dir_all(staging())?;
    tempfile::tempdir_in(staging())
}

/// Deletes what a program closed halfway has left. Another window may be using the recent ones.
pub fn tidy() {
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    for found in std::fs::read_dir(staging()).into_iter().flatten().flatten() {
        let modified = found.metadata().and_then(|m| m.modified());
        if modified.is_ok_and(|m| m.elapsed().is_ok_and(|age| age > DAY)) {
            // It is only a copy: the next time will do.
            let _ = std::fs::remove_dir_all(found.path());
        }
    }
}
