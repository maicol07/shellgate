//! Files of this PC, of every system that a [`Route`](crate::Route) reaches, and of S3 buckets.
//!
//! Remote systems are driven with POSIX commands instead of SFTP: containers,
//! pods and `sudo` have no SFTP server, and one way for all is enough.

mod bucket;
mod edit;
mod local;
mod shell;
mod sort;
mod transfer;

use std::{path::PathBuf, sync::Arc};

pub use edit::{Edit, editors};
pub use local::pick;
pub use sort::sort_by_name;
pub use transfer::{Expected, Progress, copy_dir, copy_file, read_text, write_text};

use crate::{
    catalog::{Catalog, ResolveError},
    hop::Hop,
    live::LiveError,
    paths::PathsError,
    terminal::TerminalError,
};
use bucket::Bucket;
use shell::Shell;

#[derive(Debug, thiserror::Error)]
pub enum FilesError {
    #[error(transparent)]
    Resolve(#[from] ResolveError),
    #[error(transparent)]
    Terminal(#[from] TerminalError),
    #[error(transparent)]
    Paths(#[from] PathsError),
    #[error(transparent)]
    Live(#[from] LiveError),
    #[error("{path}: {source}")]
    Local { path: String, source: std::io::Error },
    #[error("{0}")]
    Failed(String),
    #[error("no answer in time")]
    Timeout,
    #[error("it already exists")]
    Exists,
    #[error("it has changed in the meantime")]
    Changed,
    #[error("the transfer stopped before the end")]
    Incomplete,
    #[error("cancelled")]
    Cancelled,
    #[error("this is not possible here: {0}")]
    Unsupported(&'static str),
    #[error("Windows does not accept the name \"{0}\"")]
    BadName(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Dir,
    File,
    /// A link that leads nowhere, or something that is neither a file nor a directory.
    Special,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    /// For a link, the kind of what it leads to.
    pub kind: FileKind,
    pub link: bool,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: Option<u64>,
    pub owner: String,
}

pub struct Listing {
    /// Directories first, then by name.
    pub entries: Vec<FileEntry>,
    /// Whether there are more, which are not listed.
    pub truncated: bool,
}

/// Where to begin, and what else is worth a visit.
pub struct Start {
    pub home: String,
    /// Network file systems, such as EFS.
    pub mounts: Vec<String>,
}

/// Whether a POSIX system can hold it, as one component of a path.
fn is_name(name: &str) -> bool {
    !(["", ".", ".."].contains(&name) || name.contains(['/', '\0']))
}

/// The files of one system. Paths are absolute, in the form of that system.
pub struct Files(Backend);

enum Backend {
    Local,
    Shell(Shell),
    Bucket(Bucket),
}

impl Files {
    pub fn local() -> Self {
        Self(Backend::Local)
    }

    /// `as_root` uses `sudo`, which must not need a password.
    pub fn open(catalog: Arc<Catalog>, id: &str, as_root: bool) -> Result<Self, FilesError> {
        let mut route = match catalog.route(id) {
            Err(ResolveError::OnlyFiles) => {
                let (profile, name) = catalog.bucket(id)?;
                return Ok(Self(Backend::Bucket(Bucket { catalog, profile, name })));
            }
            route => route?,
        };
        match route.hops.last() {
            None => return Ok(Self::local()),
            _ if route.hops.iter().any(|h| matches!(h, Hop::Ssm { .. })) => {
                return Err(FilesError::Unsupported("files through Systems Manager"));
            }
            Some(Hop::Ssh { .. } | Hop::Wsl { .. }) => route.elevated |= as_root,
            Some(_) if as_root => return Err(FilesError::Unsupported("sudo in a container")),
            Some(_) => {}
        }
        Ok(Self(Backend::Shell(Shell::new(catalog, route))))
    }

    pub fn is_local(&self) -> bool {
        matches!(self.0, Backend::Local)
    }

    pub fn is_bucket(&self) -> bool {
        matches!(self.0, Backend::Bucket(_))
    }

    /// Whether `as_root` would work, as far as this PC knows.
    pub fn accepts_sudo(&self) -> bool {
        matches!(&self.0, Backend::Shell(shell) if shell.accepts_sudo())
    }

    pub fn start(&self) -> Result<Start, FilesError> {
        match &self.0 {
            Backend::Local => {
                Ok(Start { home: crate::paths::home()?.to_string_lossy().into_owned(), mounts: Vec::new() })
            }
            Backend::Shell(shell) => shell.start(),
            Backend::Bucket(_) => Ok(Start { home: "/".into(), mounts: Vec::new() }),
        }
    }

    pub fn list(&self, dir: &str) -> Result<Listing, FilesError> {
        let mut listing = match &self.0 {
            Backend::Local => Listing { entries: local::list(dir)?, truncated: false },
            Backend::Shell(shell) => Listing { entries: shell.list(dir)?, truncated: false },
            Backend::Bucket(bucket) => bucket.list(dir)?,
        };
        sort_by_name(&mut listing.entries);
        listing.entries.sort_by_key(|e| e.kind != FileKind::Dir);
        Ok(listing)
    }

    pub fn join(&self, dir: &str, name: &str) -> String {
        match &self.0 {
            Backend::Local => PathBuf::from(dir).join(name).to_string_lossy().into_owned(),
            _ => format!("{}/{name}", dir.strip_suffix('/').unwrap_or(dir)),
        }
    }

    /// Where something new goes. The name may come from another system: it must stay in `dir`.
    pub fn place(&self, dir: &str, name: &str) -> Result<String, FilesError> {
        match &self.0 {
            Backend::Local => local::check_name(name)?,
            _ if !is_name(name) => return Err(FilesError::BadName(name.into())),
            _ => {}
        }
        Ok(self.join(dir, name))
    }

    /// `None` at the top. On Windows the top is the list of drives, an empty path.
    pub fn parent(&self, path: &str) -> Option<String> {
        match &self.0 {
            Backend::Local if path.is_empty() => None,
            Backend::Local => match PathBuf::from(path).parent() {
                None => cfg!(windows).then(String::new),
                Some(parent) => Some(parent.to_string_lossy().into()),
            },
            _ => {
                let (parent, name) = path.strip_suffix('/').unwrap_or(path).rsplit_once('/')?;
                (!name.is_empty() || !parent.is_empty()).then(|| if parent.is_empty() { "/" } else { parent }.into())
            }
        }
    }

    /// What identifies the present content of a file, or `None` if there is nothing.
    pub fn version(&self, path: &str) -> Result<Option<String>, FilesError> {
        match &self.0 {
            Backend::Local => local::version(path),
            Backend::Shell(shell) => shell.version(path),
            Backend::Bucket(bucket) => Ok(bucket.head(path)?.map(|h| h.version)),
        }
    }

    pub fn make_dir(&self, path: &str) -> Result<(), FilesError> {
        match &self.0 {
            Backend::Local => {
                local::check_name(path.rsplit(['/', '\\']).next().unwrap_or_default())?;
                std::fs::create_dir(path).map_err(|e| local::error(path, e))
            }
            Backend::Shell(shell) => shell.make_dir(path),
            Backend::Bucket(bucket) => bucket.make_dir(path),
        }
    }

    /// Fails when something is already there.
    pub fn rename(&self, from: &str, to: &str) -> Result<(), FilesError> {
        match &self.0 {
            Backend::Local => local::rename(from, to),
            Backend::Shell(shell) => shell.rename(from, to),
            Backend::Bucket(_) => Err(FilesError::Unsupported("renaming in a bucket")),
        }
    }

    /// Deletes for good, with what a directory contains. On this PC there is Explorer, with its bin.
    pub fn delete(&self, path: &str, kind: FileKind) -> Result<(), FilesError> {
        match &self.0 {
            Backend::Local => Err(FilesError::Unsupported("deleting on this PC")),
            Backend::Shell(shell) => shell.delete(path),
            Backend::Bucket(_) if kind == FileKind::Dir => Err(FilesError::Unsupported("folders of a bucket")),
            Backend::Bucket(bucket) => bucket.delete(path),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_up() {
        let files = Files::local();
        if cfg!(windows) {
            assert_eq!(files.parent(r"C:\a\b").as_deref(), Some(r"C:\a"));
            assert_eq!(files.parent(r"C:\").as_deref(), Some(""));
        } else {
            assert_eq!((files.parent("/a").as_deref(), files.parent("/")), (Some("/"), None));
        }
        assert_eq!(files.parent(""), None);
        let route = crate::Route { hops: vec![Hop::Ssh { alias: "x".into() }], ..Default::default() };
        let files = Files(Backend::Shell(Shell::new(Arc::new(Catalog::empty()), route)));
        assert_eq!(files.parent("/a/b").as_deref(), Some("/a"));
        assert_eq!(files.parent("/a").as_deref(), Some("/"));
        assert_eq!(files.parent("/"), None);
        assert_eq!((files.join("/", "a"), files.join("/a", "b")), ("/a".into(), "/a/b".into()));
    }
}
