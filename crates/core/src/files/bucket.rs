//! Objects of an S3 bucket, through the `aws` program: it knows how the user signs in.
//!
//! Paths have a leading slash that keys do not have.

use std::{path::Path, process::Command, sync::Arc};

use serde::Deserialize;

use super::{Expected, FileEntry, FileKind, FilesError, Listing};
use crate::{
    catalog::{Catalog, epoch_seconds},
    hop::{Profile, Route},
    live::{self, LiveError, reason},
    terminal,
};

const MAX_ITEMS: &str = "--max-items=5000";

pub struct Bucket {
    pub catalog: Arc<Catalog>,
    pub profile: Profile,
    pub name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Page {
    #[serde(default)]
    contents: Option<Vec<Object>>,
    #[serde(default)]
    common_prefixes: Option<Vec<Prefix>>,
    next_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Object {
    key: String,
    size: u64,
    last_modified: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Prefix {
    prefix: String,
}

#[derive(Deserialize)]
struct Written {
    #[serde(rename = "ETag")]
    etag: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Head {
    #[serde(rename = "ContentLength")]
    pub size: u64,
    #[serde(rename = "ETag")]
    pub version: String,
}

impl Bucket {
    fn argv(&self, operation: &str, options: &[String]) -> Vec<String> {
        let bucket = format!("--bucket={}", self.name);
        let mut argv = self.profile.command(&["s3api", operation, "--output=json", &bucket]);
        argv.extend_from_slice(options);
        argv
    }

    fn run(&self, operation: &str, options: &[String]) -> Result<String, FilesError> {
        let output = live::run(&self.catalog, &Route::default(), &self.argv(operation, options))?;
        if output.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(failure(&output.stderr))
        }
    }

    pub fn list(&self, dir: &str) -> Result<Listing, FilesError> {
        let mut prefix = key(dir)?;
        if !prefix.is_empty() && !prefix.ends_with('/') {
            prefix.push('/');
        }
        let options = [format!("--prefix={prefix}"), "--delimiter=/".into(), MAX_ITEMS.into()];
        let text = self.run("list-objects-v2", &options)?;
        // Nothing at all is an empty answer.
        let page: Page =
            serde_json::from_str(if text.trim().is_empty() { "{}" } else { &text }).map_err(LiveError::from)?;
        let entry = |key: &str, kind, size, modified| {
            // The prefix itself is there when someone created the folder. An empty name cannot be opened.
            let name = key.strip_prefix(&prefix)?.trim_end_matches('/');
            let (name, owner) = (name.to_string(), String::new());
            (!name.is_empty()).then_some(FileEntry { name, kind, link: false, size, modified, owner })
        };
        let folders = page.common_prefixes.iter().flatten().filter_map(|p| entry(&p.prefix, FileKind::Dir, 0, None));
        let files = page.contents.iter().flatten();
        let files = files.filter_map(|o| entry(&o.key, FileKind::File, o.size, epoch_seconds(&o.last_modified)));
        Ok(Listing { entries: folders.chain(files).collect(), truncated: page.next_token.is_some() })
    }

    pub fn head(&self, path: &str) -> Result<Option<Head>, FilesError> {
        match self.run("head-object", &[format!("--key={}", key(path)?)]) {
            Ok(text) => Ok(Some(serde_json::from_str(&text).map_err(LiveError::from)?)),
            Err(FilesError::Failed(error)) if error.contains("(404)") => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn make_dir(&self, path: &str) -> Result<(), FilesError> {
        self.run("put-object", &[format!("--key={}/", key(path)?), "--if-none-match=*".into()]).map(drop)
    }

    pub fn delete(&self, path: &str) -> Result<(), FilesError> {
        self.run("delete-object", &[format!("--key={}", key(path)?)]).map(drop)
    }

    /// Prints the content of an object.
    pub fn read(&self, path: &str) -> Result<Command, FilesError> {
        let address = format!("s3://{}/{}", self.name, key(path)?);
        self.command(self.profile.command(&["s3", "cp", "--only-show-errors", &address, "-"]))
    }

    /// Sends a file. S3 itself refuses it if the object is not as expected.
    pub fn write(&self, path: &str, content: &Path, expected: &Expected) -> Result<Command, FilesError> {
        let mut options = vec![format!("--key={}", key(path)?), format!("--body={}", content.display())];
        match expected {
            Expected::Nothing => options.push("--if-none-match=*".into()),
            Expected::Version(version) => options.push(format!("--if-match={version}")),
            Expected::Anything => {}
        }
        self.command(self.argv("put-object", &options))
    }

    fn command(&self, argv: Vec<String>) -> Result<Command, FilesError> {
        Ok(terminal::background_argv(&self.catalog, &Route::default(), argv)?)
    }
}

pub fn written_version(answer: &[u8]) -> Result<String, FilesError> {
    Ok(serde_json::from_slice::<Written>(answer).map_err(LiveError::from)?.etag)
}

pub fn failure(errors: &str) -> FilesError {
    if errors.contains("(PreconditionFailed)") || errors.contains("(ConditionalRequestConflict)") {
        return FilesError::Changed;
    }
    FilesError::Failed(reason(errors))
}

fn key(path: &str) -> Result<String, FilesError> {
    let key = path.strip_prefix('/').unwrap_or(path);
    // `aws` would read the value from a file of this PC.
    if key.starts_with("file://") || key.starts_with("fileb://") {
        return Err(FilesError::Unsupported("a key that begins with file://"));
    }
    Ok(key.into())
}
