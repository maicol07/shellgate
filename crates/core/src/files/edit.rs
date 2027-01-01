//! Changes a file of another system with an editor of this PC.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use uuid::Uuid;

use super::{Expected, Files, FilesError, Progress, copy_file, local, transfer};
use crate::{ide, paths};

/// The copy of a file, while an editor has it open.
#[derive(Debug, Clone)]
pub struct Edit {
    pub path: String,
    local: PathBuf,
    /// The original that the copy derives from.
    original: String,
    /// The copy that the original already has.
    saved: String,
}

impl Edit {
    pub fn start(files: &Files, path: &str) -> Result<Self, FilesError> {
        let dir = paths::local_dir()?.join("edit").join(Uuid::new_v4().simple().to_string());
        std::fs::create_dir_all(&dir).map_err(|e| local::error(&dir.to_string_lossy(), e))?;
        let name = path.rsplit('/').next().unwrap_or_default();
        let local = dir.join(if local::check_name(name).is_ok() { name } else { "file.txt" });
        let copy = local.to_string_lossy().into_owned();
        let original = transfer::fetch(files, path, &copy, &Progress::default()).inspect_err(|_| discard(&dir))?;
        let saved = local::version(&copy)?.unwrap_or_default();
        Ok(Self { path: path.into(), local, original, saved })
    }

    /// Starts one of [`editors`]: never the program that Windows associates to
    /// the name, which for a file of others could be the file itself.
    pub fn open(&self, editor: &Path) -> Result<(), FilesError> {
        let mut command = Command::new(if cfg!(windows) { editor } else { Path::new(ide::OPEN) });
        if cfg!(not(windows)) {
            command.arg("-a").arg(editor);
        }
        let started = command.arg(&self.local).spawn();
        started.map(drop).map_err(|e| local::error(&editor.to_string_lossy(), e))
    }

    /// The version of the copy, if the user has saved it since the last [`Edit::send`].
    pub fn changed(&self) -> Option<String> {
        // Some editors remove the file for a moment.
        local::version(&self.local.to_string_lossy()).ok().flatten().filter(|v| *v != self.saved)
    }

    /// Replaces the original, unless someone else has changed it. With `force`, in any case.
    pub fn send(&self, files: &Files, force: bool) -> Result<Self, FilesError> {
        let copy = self.local.to_string_lossy();
        // Read first: what the user saves from now on is for the next time.
        let saved = local::version(&copy)?.ok_or(FilesError::Incomplete)?;
        let expected = if force { Expected::Anything } else { Expected::Version(self.original.clone()) };
        let original = copy_file(&Files::local(), &copy, files, &self.path, &expected, &Progress::default())?;
        Ok(Self { original, saved, ..self.clone() })
    }

    /// Deletes the copy.
    pub fn end(self) {
        discard(self.local.parent().unwrap_or(&self.local));
    }
}

fn discard(dir: &Path) {
    // An editor may still have it open. Nothing depends on this.
    let _ = std::fs::remove_dir_all(dir);
}

/// The editors of this Mac, best first: name and application.
#[cfg(not(windows))]
pub fn editors() -> Vec<(&'static str, PathBuf)> {
    let known = ["Visual Studio Code", "TextEdit"];
    known.into_iter().filter_map(|name| Some((name, ide::application(name)?))).collect()
}

/// The editors of this PC, best first: name and program.
#[cfg(windows)]
pub fn editors() -> Vec<(&'static str, PathBuf)> {
    let known = [
        ("Visual Studio Code", "LOCALAPPDATA", r"Programs\Microsoft VS Code\Code.exe"),
        ("Visual Studio Code", "ProgramFiles", r"Microsoft VS Code\Code.exe"),
        ("Notepad++", "ProgramFiles", r"Notepad++\notepad++.exe"),
        ("Notepad", "SystemRoot", r"System32\notepad.exe"),
    ];
    let mut found: Vec<(&str, PathBuf)> = known
        .into_iter()
        .filter_map(|(name, base, program)| Some((name, PathBuf::from(std::env::var_os(base)?).join(program))))
        .filter(|(_, program)| program.is_file())
        .collect();
    found.dedup_by_key(|(name, _)| *name);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_of_others_is_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let (original, copy) = (dir.path().join("original"), dir.path().join("copy").join("file"));
        std::fs::create_dir(copy.parent().unwrap()).unwrap();
        for file in [&original, &copy] {
            std::fs::write(file, "first").unwrap();
        }
        let version = |file: &Path| local::version(&file.to_string_lossy()).unwrap().unwrap();
        // As `start` makes it, but away from the folder of the user.
        let edit = Edit {
            path: original.to_string_lossy().into_owned(),
            local: copy.clone(),
            original: version(&original),
            saved: version(&copy),
        };
        let files = Files::local();
        assert_eq!(edit.changed(), None);

        std::fs::write(&copy, "mine, longer").unwrap();
        assert!(edit.changed().is_some());
        let sent = edit.send(&files, false).unwrap();
        assert_eq!(std::fs::read_to_string(&original).unwrap(), "mine, longer");
        assert_eq!(sent.changed(), None);

        std::fs::write(&original, "of someone else").unwrap();
        std::fs::write(&copy, "mine again").unwrap();
        assert!(sent.send(&files, false).is_err());
        assert_eq!(std::fs::read_to_string(&original).unwrap(), "of someone else");
        sent.send(&files, true).unwrap();
        assert_eq!(std::fs::read_to_string(&original).unwrap(), "mine again");

        sent.end();
        assert!(!copy.exists() && original.exists());
    }
}
