use std::{
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum PathsError {
    #[error("environment variable {0} is not set")]
    Missing(&'static str),
    #[error("cannot write {}: {source}", path.display())]
    Write { path: PathBuf, source: std::io::Error },
    #[error("cannot keep the other users out of {}: {reason}", path.display())]
    Protect { path: PathBuf, reason: String },
}

pub fn home() -> Result<PathBuf, PathsError> {
    std::env::home_dir().ok_or(PathsError::Missing("USERPROFILE"))
}

pub fn data_dir() -> Result<PathBuf, PathsError> {
    let base = std::env::var_os("APPDATA").ok_or(PathsError::Missing("APPDATA"))?;
    Ok(PathBuf::from(base).join("shellgate"))
}

/// For what can be downloaded again, such as repository clones.
pub fn cache_dir() -> Result<PathBuf, PathsError> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or(PathsError::Missing("LOCALAPPDATA"))?;
    Ok(PathBuf::from(base).join("shellgate"))
}

/// Leaves the folders of Shellgate to this user, SYSTEM and the administrators.
///
/// Other programs open `%APPDATA%` to accounts of their own, such as those of a
/// sandbox. OpenSSH refuses a configuration that they can change, and rightly so.
#[cfg(windows)]
pub fn protect() -> Result<(), PathsError> {
    for path in [data_dir()?, cache_dir()?] {
        std::fs::create_dir_all(&path).map_err(|source| PathsError::Write { path: path.clone(), source })?;
        crate::private::protect(&path).map_err(|reason| PathsError::Protect { path, reason })?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn protect() -> Result<(), PathsError> {
    Ok(())
}

/// Replaces a file in one step, so that a concurrent reader never sees half of it.
pub fn write_atomic(path: &Path, content: &str) -> Result<(), PathsError> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == content) {
        return Ok(());
    }
    let error = |source| PathsError::Write { path: path.to_path_buf(), source };
    let parent = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(error)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(error)?;
    temporary.write_all(content.as_bytes()).map_err(error)?;
    temporary.persist(path).map_err(|e| error(e.error))?;
    Ok(())
}
