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
