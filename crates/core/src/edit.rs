//! Changes to the entries of a vault clone. Unknown fields stay as they are.

use std::path::Path;

use serde_json::{Value, json};

use crate::{
    crypto::is_encrypted,
    json,
    paths::{self, PathsError},
    repo::{self, Repository},
    ssh_config,
    sync::Lock,
};

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error("this connection is not in a vault that Shellgate can write")]
    ReadOnly,
    #[error("this entry is encrypted and cannot be changed yet")]
    Encrypted,
    #[error("the {0} is empty or contains characters that are not allowed")]
    Invalid(&'static str),
    #[error("the gateway would lead back to this connection")]
    Loop,
    #[error("other entries depend on it: {}", .0.join(", "))]
    InUse(Vec<String>),
    #[error("cannot change {file}: {source}")]
    File { file: String, source: std::io::Error },
    #[error("cannot read {0}")]
    Malformed(String),
    #[error(transparent)]
    Paths(#[from] PathsError),
}

/// What the user can change in an entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub name: String,
    pub tags: Vec<String>,
    pub notes: String,
    pub category: String,
    /// Present for SSH connections and EC2 instances only.
    pub ssh: Option<SshDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshDraft {
    /// `None` for EC2 instances: AWS gives their address.
    pub host: Option<String>,
    pub port: u16,
    pub gateway: Option<String>,
    pub login: LoginDraft,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginDraft {
    /// A user name written in the connection. It may be empty.
    User(String),
    /// The id of an identity of the vault.
    Identity(String),
}

impl Draft {
    pub fn check(&self) -> Result<(), EditError> {
        let line = |text: &str| !text.trim().is_empty() && !text.contains(char::is_control);
        if !line(&self.name) {
            return Err(EditError::Invalid("name"));
        }
        if !self.tags.iter().all(|t| line(t)) {
            return Err(EditError::Invalid("tag"));
        }
        let Some(ssh) = &self.ssh else { return Ok(()) };
        if ssh.host.as_ref().is_some_and(|h| !ssh_config::is_host(h)) {
            return Err(EditError::Invalid("host name"));
        }
        if ssh.port == 0 {
            return Err(EditError::Invalid("port"));
        }
        match &ssh.login {
            LoginDraft::User(user) if !user.is_empty() && !ssh_config::is_user(user) => {
                Err(EditError::Invalid("user name"))
            }
            _ => Ok(()),
        }
    }
}

/// Creates an SSH connection and returns its id.
pub fn create(vault: &Path, draft: &Draft, now: &str) -> Result<String, EditError> {
    let Some(ssh) = &draft.ssh else { return Err(EditError::Malformed("a connection without a host".into())) };
    let _lock = lock(vault)?;
    let id = uuid::Uuid::new_v4().to_string();
    let entry = json!({
        "uuid": id, "name": draft.name, "categoryUuid": draft.category, "breakOutCategoryUuid": null,
        "color": null, "icon": null, "template": false, "pinToTop": false, "orderIndex": 0, "created": now,
        "tags": draft.tags,
    });
    let store = json!({
        "type": "ssh", "gateway": ssh.gateway, "useGatewayWithProxyJump": null, "host": ssh.host, "port": ssh.port,
        "identity": login(&ssh.login), "dontInteractWithSystem": false, "forwardX11": false,
        "disableShellInitTimeout": null, "additionalOptions": null,
    });
    let dir = vault.join("stores").join(&id);
    write(&dir.join("store.json"), &store)?;
    write_notes(&dir, &draft.notes)?;
    write(&dir.join("entry.json"), &entry)?;
    Ok(id)
}

/// Writes only the fields that differ between the two drafts.
pub fn update(vault: &Path, id: &str, old: &Draft, new: &Draft) -> Result<(), EditError> {
    let _lock = lock(vault)?;
    let dir = vault.join("stores").join(id);
    let ssh = match (&old.ssh, &new.ssh) {
        (Some(old), Some(new)) if old != new => {
            let mut store = read(&dir.join("store.json"))?;
            patch_ssh(&mut store, old, new);
            Some(store)
        }
        _ => None,
    };
    if old.notes != new.notes {
        if dir.join("notes.json").exists() {
            return Err(EditError::Encrypted);
        }
        write_notes(&dir, &new.notes)?;
    }
    if (&old.name, &old.tags, &old.category) != (&new.name, &new.tags, &new.category) {
        let mut entry = read(&dir.join("entry.json"))?;
        for (field, changed, value) in [
            ("name", old.name != new.name, json!(new.name)),
            ("categoryUuid", old.category != new.category, json!(new.category)),
            ("tags", old.tags != new.tags, json!(new.tags)),
        ] {
            if changed {
                entry[field] = value;
            }
        }
        write(&dir.join("entry.json"), &entry)?;
    }
    ssh.map_or(Ok(()), |store| write(&dir.join("store.json"), &store))
}

pub fn delete(vault: &Path, id: &str) -> Result<(), EditError> {
    let _lock = lock(vault)?;
    let dir = vault.join("stores").join(id);
    std::fs::remove_dir_all(&dir).map_err(|source| EditError::File { file: id.into(), source })
}

/// Links a connection to a repository, or removes the link.
pub fn set_repository(vault: &Path, id: &str, repository: Option<&Repository>) -> Result<(), EditError> {
    let _lock = lock(vault)?;
    let file = vault.join(repo::LINKS);
    let mut links = if file.exists() { read(&file)? } else { json!({}) };
    let entries = links.as_object_mut().expect("`read` gives objects");
    match repository {
        Some(repository) => drop(entries.insert(id.into(), repo::link_value(repository))),
        None => drop(entries.remove(id)),
    }
    write(&file, &links)
}

fn patch_ssh(store: &mut Value, old: &SshDraft, new: &SshDraft) {
    if old.host != new.host {
        store["host"] = json!(new.host);
    }
    if old.port != new.port {
        store["port"] = json!(new.port);
    }
    if old.gateway != new.gateway {
        store["gateway"] = json!(new.gateway);
    }
    if old.login != new.login {
        match (&new.login, store.pointer_mut("/identity/identityStore")) {
            // The key and the password of the connection stay.
            (LoginDraft::User(user), Some(identity)) => identity["username"] = json!(user),
            _ => store["identity"] = login(&new.login),
        }
    }
}

fn login(login: &LoginDraft) -> Value {
    match login {
        LoginDraft::Identity(id) => json!({"type": "ref", "ref": id}),
        LoginDraft::User(user) => json!({"type": "inPlace", "identityStore": {
            "type": "localIdentity", "username": user, "password": {"type": "none"}, "sshIdentity": {"type": "none"},
        }}),
    }
}

fn lock(vault: &Path) -> Result<Lock, EditError> {
    Lock::acquire(vault).map_err(|source| EditError::File { file: "the vault lock".into(), source })
}

fn read(file: &Path) -> Result<Value, EditError> {
    let name = || file.display().to_string();
    let text = std::fs::read(file).map_err(|source| EditError::File { file: name(), source })?;
    match serde_json::from_slice::<Value>(&text) {
        Ok(value) if is_encrypted(&value) => Err(EditError::Encrypted),
        Ok(value) if value.is_object() => Ok(value),
        _ => Err(EditError::Malformed(name())),
    }
}

fn write(file: &Path, value: &Value) -> Result<(), EditError> {
    Ok(paths::write_atomic(file, &json::to_string(value))?)
}

fn write_notes(dir: &Path, notes: &str) -> Result<(), EditError> {
    let file = dir.join("notes.md");
    if !notes.trim().is_empty() {
        return Ok(paths::write_atomic(&file, notes)?);
    }
    match std::fs::remove_file(&file) {
        Err(source) if source.kind() != std::io::ErrorKind::NotFound => {
            Err(EditError::File { file: file.display().to_string(), source })
        }
        _ => Ok(()),
    }
}
