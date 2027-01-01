//! Changes to the entries of a vault clone. Unknown fields stay as they are.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::{
    crypto::is_encrypted,
    json,
    paths::{self, PathsError},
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
    #[error("a connection of a team names an identity of the team, not a user")]
    Personal,
    #[error("the gateway or the identity is in another vault")]
    OtherVault,
    #[error("the default category cannot be moved or deleted")]
    DefaultCategory,
    #[error("a category cannot go inside itself")]
    InsideItself,
    #[error("the vault has no other category for the connections of this one")]
    NoOtherCategory,
    #[error("the vault has entries under another key: set the secrets of its identities in XPipe")]
    OtherKey,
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

pub(crate) fn is_line(text: &str) -> bool {
    !text.trim().is_empty() && !text.contains(char::is_control)
}

impl Draft {
    pub fn check(&self) -> Result<(), EditError> {
        if !is_line(&self.name) {
            return Err(EditError::Invalid("name"));
        }
        if !self.tags.iter().all(|t| is_line(t)) {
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

/// Creates an SSH connection.
pub fn create(vault: &Path, id: &str, draft: &Draft, now: &str) -> Result<(), EditError> {
    let Some(ssh) = &draft.ssh else { return Err(EditError::Malformed("a connection without a host".into())) };
    let _lock = lock(vault)?;
    let entry = entry(id, &draft.name, &draft.category, &draft.tags, now);
    let store = json!({
        "type": "ssh", "gateway": ssh.gateway, "useGatewayWithProxyJump": null, "host": ssh.host, "port": ssh.port,
        "identity": login(&ssh.login), "dontInteractWithSystem": false, "forwardX11": false,
        "disableShellInitTimeout": null, "additionalOptions": null,
    });
    let dir = vault.join("stores").join(id);
    write(&dir.join("store.json"), &store)?;
    write_notes(&dir, &draft.notes)?;
    write(&dir.join("entry.json"), &entry)
}

/// Writes the store of an entry, and makes the entry if it does not exist.
pub fn put(vault: &Path, id: &str, name: &str, category: &str, store: &Value, now: &str) -> Result<(), EditError> {
    let _lock = lock(vault)?;
    let dir = vault.join("stores").join(id);
    write(&dir.join("store.json"), store)?;
    let file = dir.join("entry.json");
    if file.exists() { Ok(()) } else { write(&file, &entry(id, name, category, &[], now)) }
}

fn entry(id: &str, name: &str, category: &str, tags: &[String], now: &str) -> Value {
    json!({
        "uuid": id, "name": name, "categoryUuid": category, "breakOutCategoryUuid": null, "color": null, "icon": null,
        "template": false, "pinToTop": false, "orderIndex": 0, "created": now, "tags": tags,
    })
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

/// Changes the name of an entry and its store, each file only if it differs.
pub fn update_store(vault: &Path, id: &str, name: &str, change: impl FnOnce(&mut Value)) -> Result<(), EditError> {
    let _lock = lock(vault)?;
    let dir = vault.join("stores").join(id);
    let (old, mut entry) = (read(&dir.join("store.json"))?, read(&dir.join("entry.json"))?);
    let mut store = old.clone();
    change(&mut store);
    if entry["name"] != name {
        entry["name"] = json!(name);
        write(&dir.join("entry.json"), &entry)?;
    }
    if store != old { write(&dir.join("store.json"), &store) } else { Ok(()) }
}

fn category_file(vault: &Path, id: &str) -> PathBuf {
    vault.join("categories").join(id).join("category.json")
}

pub fn create_category(
    vault: &Path,
    id: &str,
    (name, parent, identity): (&str, &str, Option<&str>),
    now: &str,
) -> Result<(), EditError> {
    let _lock = lock(vault)?;
    let category = json!({
        "uuid": id, "name": name, "parentUuid": parent,
        "config": {
            "color": null, "confirmAllConfigurationChanges": null, "confirmAllModifications": null,
            "defaultGatewayStore": null, "defaultIdentityStore": identity, "dontAllowScripts": null,
            // Otherwise XPipe would keep it out of the repository.
            "sync": true,
        },
        "icon": null, "orderIndex": 0.0, "created": now,
    });
    write(&category_file(vault, id), &category)
}

pub fn update_category(
    vault: &Path,
    id: &str,
    (name, parent, identity): (&str, &str, Option<&str>),
) -> Result<(), EditError> {
    let _lock = lock(vault)?;
    let file = category_file(vault, id);
    let old = read(&file)?;
    let mut new = old.clone();
    (new["name"], new["parentUuid"]) = (json!(name), json!(parent));
    if old["config"]["defaultIdentityStore"] != json!(identity) {
        new["config"]["defaultIdentityStore"] = json!(identity);
    }
    if new != old { write(&file, &new) } else { Ok(()) }
}

/// Deletes a category, after moving the categories in it to `parent` and the entries to `entries`.
pub fn delete_category(vault: &Path, id: &str, parent: &str, entries: Option<&str>) -> Result<(), EditError> {
    let _lock = lock(vault)?;
    // Everything is read before the first change: what is encrypted stops it in time.
    let mut changes = Vec::new();
    for file in files(&vault.join("stores"), "entry.json")? {
        let mut entry = read(&file)?;
        let (is_inside, is_above) = (entry["categoryUuid"] == id, entry["breakOutCategoryUuid"] == id);
        if is_inside {
            entry["categoryUuid"] = json!(entries.ok_or(EditError::NoOtherCategory)?);
        }
        if is_above {
            entry["breakOutCategoryUuid"] = Value::Null;
        }
        if is_inside || is_above {
            changes.push((file, entry));
        }
    }
    for file in files(&vault.join("categories"), "category.json")? {
        let mut category = read(&file)?;
        if category["parentUuid"] == id {
            category["parentUuid"] = json!(parent);
            changes.push((file, category));
        }
    }
    changes.iter().try_for_each(|(file, value)| write(file, value))?;
    std::fs::remove_dir_all(vault.join("categories").join(id))
        .map_err(|source| EditError::File { file: id.into(), source })
}

/// The file `name` of each folder in `dir`, where there is one.
fn files(dir: &Path, name: &str) -> Result<Vec<PathBuf>, EditError> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let error = |source| EditError::File { file: dir.display().to_string(), source };
    let folders = std::fs::read_dir(dir).map_err(error)?.collect::<Result<Vec<_>, _>>().map_err(error)?;
    Ok(folders.into_iter().map(|f| f.path().join(name)).filter(|f| f.exists()).collect())
}

/// Changes one of the files that only Shellgate has in a vault.
pub fn update_extra(vault: &Path, name: &str, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), EditError> {
    let _lock = lock(vault)?;
    let file = vault.join(name);
    let mut value = if file.exists() { read(&file)? } else { json!({}) };
    change(value.as_object_mut().expect("`read` gives objects"));
    write(&file, &value)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Draft {
        let login = LoginDraft::User("me".into());
        let ssh = SshDraft { host: Some("h.example".into()), port: 22, gateway: None, login };
        Draft { name: "Web".into(), category: "c".into(), ssh: Some(ssh), ..Default::default() }
    }

    #[test]
    fn what_is_not_valid_is_refused() {
        assert!(draft().check().is_ok());
        type Change = fn(&mut Draft);
        let wrong: [(&str, Change); 7] = [
            ("name", |d| d.name = " ".into()),
            ("name", |d| d.name = "a\nb".into()),
            ("tag", |d| d.tags = vec!["ok".into(), String::new()]),
            ("host name", |d| d.ssh.as_mut().unwrap().host = Some("-oProxyCommand=x".into())),
            ("host name", |d| d.ssh.as_mut().unwrap().host = Some(String::new())),
            ("port", |d| d.ssh.as_mut().unwrap().port = 0),
            ("user name", |d| d.ssh.as_mut().unwrap().login = LoginDraft::User("a b".into())),
        ];
        for (field, change) in wrong {
            let mut draft = draft();
            change(&mut draft);
            assert!(matches!(draft.check(), Err(EditError::Invalid(f)) if f == field), "{draft:?}");
        }
    }

    #[test]
    fn a_change_keeps_what_it_is_not_about() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault");
        let (entry, store) = (vault.join("stores/x/entry.json"), vault.join("stores/x/store.json"));
        create(&vault, "x", &draft(), "now").unwrap();
        for file in [&entry, &store] {
            let mut value = read(file).unwrap();
            value["future"] = json!({"kept": 1});
            value["identity"]["identityStore"]["sshIdentity"] = json!({"type": "file"});
            write(file, &value).unwrap();
        }
        let before = std::fs::read(&entry).unwrap();

        let mut new = draft();
        let ssh = new.ssh.as_mut().unwrap();
        (ssh.port, ssh.login) = (23, LoginDraft::User("you".into()));
        new.notes = "note".into();
        update(&vault, "x", &draft(), &new).unwrap();
        let changed = read(&store).unwrap();
        let login = &changed["identity"]["identityStore"];
        assert_eq!(
            (&changed["port"], &changed["host"], &changed["future"]["kept"]),
            (&json!(23), &json!("h.example"), &json!(1))
        );
        assert_eq!((&login["username"], &login["sshIdentity"]["type"]), (&json!("you"), &json!("file")));
        assert_eq!(std::fs::read(&entry).unwrap(), before, "nothing in it has changed");
        assert_eq!(std::fs::read_to_string(vault.join("stores/x/notes.md")).unwrap(), "note");

        update(&vault, "x", &new, &Draft { notes: String::new(), ..new.clone() }).unwrap();
        assert!(!vault.join("stores/x/notes.md").exists());
    }

    #[test]
    fn a_category_goes_only_when_what_is_in_it_has_a_place() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault");
        create_category(&vault, "c", ("Old", "top", None), "now").unwrap();
        create_category(&vault, "inner", ("Inner", "c", None), "now").unwrap();
        create(&vault, "x", &draft(), "now").unwrap();

        assert!(matches!(delete_category(&vault, "c", "top", None), Err(EditError::NoOtherCategory)));
        assert!(category_file(&vault, "c").exists());
        assert_eq!(read(&category_file(&vault, "inner")).unwrap()["parentUuid"], "c");

        delete_category(&vault, "c", "top", Some("other")).unwrap();
        assert!(!category_file(&vault, "c").exists());
        assert_eq!(read(&category_file(&vault, "inner")).unwrap()["parentUuid"], "top");
        assert_eq!(read(&vault.join("stores/x/entry.json")).unwrap()["categoryUuid"], "other");
    }
}
