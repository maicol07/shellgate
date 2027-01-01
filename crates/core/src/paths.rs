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
    std::env::home_dir().ok_or(PathsError::Missing(if cfg!(windows) { "USERPROFILE" } else { "HOME" }))
}

#[cfg(not(windows))]
pub fn data_dir() -> Result<PathBuf, PathsError> {
    Ok(home()?.join("Library/Application Support/shellgate"))
}

/// For what can be downloaded again: the system may empty it.
#[cfg(not(windows))]
pub fn cache_dir() -> Result<PathBuf, PathsError> {
    Ok(home()?.join("Library/Caches/shellgate"))
}

/// For what belongs to this PC but must not be lost, such as clones with changes not pushed yet and files being edited.
pub fn local_dir() -> Result<PathBuf, PathsError> {
    if cfg!(windows) { cache_dir() } else { data_dir() }
}

#[cfg(windows)]
pub fn data_dir() -> Result<PathBuf, PathsError> {
    let base = std::env::var_os("APPDATA").ok_or(PathsError::Missing("APPDATA"))?;
    Ok(PathBuf::from(base).join("shellgate"))
}

/// For what can be downloaded again, such as repository clones.
#[cfg(windows)]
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

/// Leaves the folders of Shellgate to this user.
#[cfg(not(windows))]
pub fn protect() -> Result<(), PathsError> {
    use std::os::unix::fs::PermissionsExt;
    for path in [data_dir()?, cache_dir()?] {
        std::fs::create_dir_all(&path)
            .and_then(|()| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)))
            .map_err(|source| PathsError::Write { path, source })?;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_whole() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("new folder").join("file");
        for text in ["a long text", "short", "short"] {
            write_atomic(&file, text).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        }
        // Where it cannot write, the old one and no temporary file are left.
        assert!(write_atomic(file.parent().unwrap(), "text").is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "short");
    }
}
