//! The files of this PC.

use std::{
    fs::Metadata,
    io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use super::{FileEntry, FileKind, FilesError};

pub fn error(path: &str, source: io::Error) -> FilesError {
    match source.kind() {
        io::ErrorKind::AlreadyExists => FilesError::Exists,
        _ => FilesError::Local { path: path.into(), source },
    }
}

pub fn list(dir: &str) -> Result<Vec<FileEntry>, FilesError> {
    if dir.is_empty() {
        let drives = (b'A'..=b'Z').map(|d| format!("{}:\\", d as char)).filter(|d| Path::new(d).exists());
        return Ok(drives.map(|name| entry(name, None)).collect());
    }
    let mut out = Vec::new();
    for found in std::fs::read_dir(dir).map_err(|e| error(dir, e))? {
        let found = found.map_err(|e| error(dir, e))?;
        // Links included: what they lead to decides what can be done.
        let metadata = std::fs::metadata(found.path()).ok();
        let mut entry = entry(found.file_name().to_string_lossy().into_owned(), metadata.as_ref());
        entry.link = found.file_type().is_ok_and(|t| t.is_symlink());
        if metadata.is_none() {
            entry.kind = FileKind::Special;
        }
        out.push(entry);
    }
    Ok(out)
}

/// The files at these paths, each with its directory. Drives are left out.
pub fn pick(paths: &[PathBuf]) -> Vec<(String, FileEntry)> {
    let picked = paths.iter().filter_map(|path| {
        let (dir, name) = (path.parent()?, path.file_name()?);
        let metadata = std::fs::metadata(path).ok()?;
        Some((dir.to_string_lossy().into_owned(), entry(name.to_string_lossy().into_owned(), Some(&metadata))))
    });
    picked.collect()
}

/// Without metadata it is a drive.
fn entry(name: String, metadata: Option<&Metadata>) -> FileEntry {
    let is_dir = metadata.is_none_or(Metadata::is_dir);
    FileEntry {
        name,
        kind: if is_dir { FileKind::Dir } else { FileKind::File },
        link: false,
        size: if is_dir { 0 } else { metadata.map_or(0, Metadata::len) },
        modified: metadata.and_then(|m| m.modified().ok()?.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()),
        owner: String::new(),
    }
}

pub fn version(path: &str) -> Result<Option<String>, FilesError> {
    match std::fs::metadata(path) {
        Ok(metadata) => Ok(Some(version_of(&metadata))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(error(path, e)),
    }
}

pub fn version_of(metadata: &Metadata) -> String {
    let time = metadata.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
    format!("{}:{}", metadata.len(), time.as_nanos())
}

pub fn rename(from: &str, to: &str) -> Result<(), FilesError> {
    check_name(to.rsplit(['/', '\\']).next().unwrap_or_default())?;
    // Only the letter case may change in place.
    if from.to_lowercase() != to.to_lowercase() && Path::new(to).symlink_metadata().is_ok() {
        return Err(FilesError::Exists);
    }
    std::fs::rename(from, to).map_err(|e| error(from, e))
}

/// Names come from other systems, where `..\x`, `a:b` and `CON` are plain files.
pub fn check_name(name: &str) -> Result<(), FilesError> {
    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    let base = name.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let port = base.strip_prefix("COM").or(base.strip_prefix("LPT")).is_some_and(|n| n.chars().count() == 1);
    let bad = name.is_empty()
        || name.ends_with(['.', ' '])
        || name.contains(|c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        || DEVICES.contains(&base.as_str())
        || (port && base.ends_with(|c: char| c.is_ascii_digit() || "¹²³".contains(c)));
    if bad { Err(FilesError::BadName(name.into())) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_names_with_a_meaning() {
        for good in ["a", ".env", "a b.txt", "console", "com10", "lpt", "perché.md"] {
            assert!(check_name(good).is_ok(), "{good}");
        }
        for bad in ["", "..", ".", "a:b", r"..\x", "a/b", "con", "NUL.txt", "com1", "LPT9.log", "a.", "a ", "a\nb"] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }
}
