//! The identities of XPipe: a user, a password and a key that several connections share.

use std::path::Path;

use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, is_identity, now, refers_to, rfc3339, sorted},
    crypto::{VAULT_PRINCIPAL, is_encrypted},
    edit::{self, EditError},
    password, ssh_config,
    store::{Login, Store},
    team::Mapped,
    vault::{Entry, Vault},
};

/// Where XPipe keeps the identities that it syncs. The local ones never reach the repository.
const SYNCED: &str = "69aa5040-28dc-451e-b4ff-1192ce5e1e3c";
/// The folder of the vault, in the paths of XPipe.
const DATA: &str = "<DATA>";

/// How an identity gives its password. It has no `Debug`, which would show it.
#[derive(Clone, PartialEq, Eq)]
pub enum PasswordDraft {
    None,
    /// Asked at every connection.
    Prompt,
    /// In the vault. Empty for the one already there, which is never read back.
    Vault(String),
    /// The entry of the password manager of XPipe. Shellgate does not use it: see [`password::Password::from_strategy`].
    Manager(String),
    /// Another one of XPipe, which can only be kept.
    Other,
}

#[derive(Clone, PartialEq, Eq)]
pub enum KeyDraft {
    None,
    /// The SSH agent, with the public half of the key to use. It may be empty.
    Agent(String),
    /// The agent of the password manager, with the name of the key.
    Manager(String),
    /// What `ssh` finds by itself.
    External,
    File {
        /// As XPipe writes it.
        file: String,
        /// Empty for the one already there, or for none.
        passphrase: String,
    },
    /// Another one of XPipe, which can only be kept.
    Other,
}

/// What the user can change in an identity.
#[derive(Clone, PartialEq, Eq)]
pub struct IdentityDraft {
    pub name: String,
    /// It may be empty.
    pub user: String,
    pub password: PasswordDraft,
    pub key: KeyDraft,
}

/// An identity in the list.
pub struct IdentityInfo {
    pub id: String,
    pub name: String,
    pub user: String,
    pub has_password: bool,
    pub has_key: bool,
    /// Whether a connection can use it: XPipe also has groups of identities.
    pub supported: bool,
    pub editable: bool,
    /// The names of what needs it.
    pub users: Vec<String>,
}

fn login(entry: &Entry) -> Option<&Login> {
    match &entry.store {
        Store::LocalIdentity(login) | Store::SyncedIdentity(login) => Some(login),
        _ => None,
    }
}

fn is_given(strategy: &Option<Value>) -> bool {
    strategy.as_ref().is_some_and(|s| !s.is_null() && s["type"] != "none")
}

impl PasswordDraft {
    fn read(strategy: &Value) -> Self {
        match strategy["type"].as_str() {
            None | Some("none") => Self::None,
            Some("prompt") => Self::Prompt,
            Some("inPlace") => Self::Vault(String::new()),
            Some("passwordManager") => Self::Manager(strategy["key"].as_str().unwrap_or_default().into()),
            Some(_) => Self::Other,
        }
    }

    fn strategy(&self) -> Result<Value, EditError> {
        match self {
            Self::None => Ok(json!({"type": "none"})),
            Self::Prompt => Ok(json!({"type": "prompt"})),
            Self::Vault(text) if !text.is_empty() => password::in_vault(text).ok_or(EditError::Invalid("password")),
            Self::Manager(key) if edit::is_line(key) => Ok(json!({"type": "passwordManager", "key": key})),
            Self::Vault(_) | Self::Manager(_) | Self::Other => Err(EditError::Invalid("password")),
        }
    }
}

impl KeyDraft {
    fn read(strategy: &Value) -> Self {
        let text = |name: &str| strategy[name].as_str().unwrap_or_default().to_string();
        match strategy["type"].as_str() {
            None | Some("none") => Self::None,
            Some("sshAgent") => Self::Agent(text("publicKey")),
            Some("passwordManagerAgent") => Self::Manager(text("identifier")),
            Some("otherExternal") => Self::External,
            Some("file") => Self::File { file: text("file"), passphrase: String::new() },
            Some(_) => Self::Other,
        }
    }

    /// `old` is the decrypted strategy that this one replaces.
    fn strategy(&self, old: &Value, vault: &Path) -> Result<Value, EditError> {
        let is_public = |key: &str| key.is_empty() || (edit::is_line(key) && ssh_config::is_safe(key));
        match self {
            Self::None => Ok(json!({"type": "none"})),
            Self::External => Ok(json!({"type": "otherExternal"})),
            // The other fields of the same kind stay.
            Self::Agent(key) if is_public(key) => {
                let key = Some(key).filter(|k| !k.is_empty());
                Ok(changed(old, "sshAgent", "publicKey", json!(key)))
            }
            Self::Manager(name) if edit::is_line(name) => {
                Ok(changed(old, "passwordManagerAgent", "identifier", json!(name)))
            }
            Self::File { file, passphrase } => {
                let secret = match passphrase.as_str() {
                    "" => json!({"type": "none"}),
                    text => password::in_vault(text).ok_or(EditError::Invalid("passphrase"))?,
                };
                if old["type"] == "file" && old["file"] == json!(file) {
                    return Ok(changed(old, "file", "password", secret));
                }
                // XPipe refuses a synced identity whose key is not in the vault.
                if !files(vault).contains(file) {
                    return Err(EditError::Invalid("key file"));
                }
                let public = std::fs::read_to_string(vault.join(format!("{}.pub", file.replace(DATA, "data")))).ok();
                let public = public.map(|p| p.trim().to_string());
                Ok(json!({"type": "file", "file": file, "password": secret, "publicKey": public}))
            }
            Self::Agent(_) => Err(EditError::Invalid("public key")),
            Self::Manager(_) | Self::Other => Err(EditError::Invalid("key")),
        }
    }
}

fn changed(old: &Value, kind: &str, field: &str, value: Value) -> Value {
    let mut out = if old["type"] == kind { old.clone() } else { json!({"type": kind}) };
    out[field] = value;
    out
}

/// The private keys in the vault, as XPipe writes their paths.
fn files(vault: &Path) -> Vec<String> {
    let files = std::fs::read_dir(vault.join("data").join("keys")).into_iter().flatten().flatten();
    let files = files.filter(|f| f.file_type().is_ok_and(|t| t.is_file()));
    let names = files.filter_map(|f| f.file_name().into_string().ok()).filter(|n| !n.ends_with(".pub"));
    let mut out: Vec<String> = names.filter(|n| ssh_config::is_safe(n)).map(|n| format!("{DATA}/keys/{n}")).collect();
    out.sort();
    out
}

/// The password and the key of an identity, decrypted. `None` if some are for other users or roles.
fn open(vault: &Vault, entry: &Entry) -> Option<(Value, Value)> {
    let login = login(entry)?;
    let is_for_all = match &entry.raw["accessScope"] {
        Value::Null => true,
        Value::Array(principals) => principals.iter().all(|p| p == VAULT_PRINCIPAL),
        _ => false,
    };
    if !is_for_all {
        return None;
    }
    let open = |value: &Option<Value>| vault.key.open(value.clone().unwrap_or_default());
    Some((open(&login.password)?, open(&login.ssh_identity)?))
}

/// Whether some entries are under a key that XPipe asks its user for. A secret under the
/// one in the vault would be less protected than the user expects.
fn has_other_key(vault: &Vault) -> bool {
    fn is_other(value: &Value) -> bool {
        match value {
            Value::Object(fields) if is_encrypted(value) => {
                fields["secrets"].as_array().is_none_or(|s| s.iter().any(|s| s["principal"] != VAULT_PRINCIPAL))
            }
            Value::Object(fields) => fields.values().any(is_other),
            Value::Array(values) => values.iter().any(is_other),
            _ => false,
        }
    }
    !vault.unreadable.is_empty() || vault.entries.values().any(|e| is_other(&e.raw))
}

/// Encrypts all that says something, as XPipe does.
fn seal(vault: &Vault, strategy: Value, old: &Value) -> Result<Value, EditError> {
    if strategy["type"] == "none" {
        return Ok(strategy);
    }
    if has_other_key(vault) {
        let has_secret = [&strategy, &strategy["password"]].iter().any(|s| s["type"] == "inPlace");
        return if has_secret { Err(EditError::OtherKey) } else { Ok(strategy) };
    }
    vault.key.seal(&strategy, old).ok_or(EditError::ReadOnly)
}

impl Catalog {
    /// The identities of the user, by name. Those of the teams are in [`Catalog::team_identities`].
    pub fn identity_list(&self) -> Vec<IdentityInfo> {
        let vaults = self.vaults().filter(|v| v.team.is_none());
        let entries = vaults.flat_map(|v| v.entries.values()).filter(|e| e.type_name.ends_with("Identity"));
        let mut out: Vec<IdentityInfo> = entries
            .map(|entry| {
                let login = login(entry);
                IdentityInfo {
                    id: entry.id.clone(),
                    name: entry.name.clone(),
                    user: login.and_then(|l| l.username.clone()).unwrap_or_default(),
                    has_password: login.is_some_and(|l| is_given(&l.password)),
                    has_key: login.is_some_and(|l| is_given(&l.ssh_identity)),
                    supported: is_identity(entry),
                    editable: self.identity_draft(&entry.id).is_some(),
                    users: self.identity_users(&entry.id),
                }
            })
            .collect();
        out.sort_by_cached_key(|i| (i.name.to_lowercase(), i.id.clone()));
        out
    }

    /// Whether [`Catalog::save_identity`] can add one.
    pub fn takes_identities(&self) -> bool {
        self.identity_vault().is_some()
    }

    fn identity_vault(&self) -> Option<&Vault> {
        self.target(None).filter(|v| v.writable && v.team.is_none())
    }

    /// The fields of an identity that can be changed, if any.
    pub fn identity_draft(&self, id: &str) -> Option<IdentityDraft> {
        let vault = self.vault_of(id).filter(|v| v.writable && v.team.is_none())?;
        let entry = &vault.entries[id];
        let (password, key) = open(vault, entry)?;
        Some(IdentityDraft {
            name: entry.name.clone(),
            user: login(entry)?.username.clone().unwrap_or_default(),
            password: PasswordDraft::read(&password),
            key: KeyDraft::read(&key),
        })
    }

    /// The private keys that an identity, or a new one, can use: those already in the vault.
    pub fn key_files(&self, id: Option<&str>) -> Vec<String> {
        let vault = id.map_or_else(|| self.identity_vault(), |id| self.vault_of(id));
        vault.map(|v| files(&v.dir)).unwrap_or_default()
    }

    /// The names of what needs an identity: entries, categories, AWS profiles and identities of the teams.
    fn identity_users(&self, id: &str) -> Vec<String> {
        let entries = self.entries().filter(|(_, e)| refers_to(&e.raw, id)).map(|(_, e)| e.name.clone());
        let categories = self.vaults().flat_map(|v| v.categories.values());
        let categories = categories.filter(|c| c.default_identity() == Some(id)).map(|c| c.name.clone());
        let groups = self.vaults().flat_map(|v| &v.groups).filter(|(_, identity)| *identity == id);
        // The choice for a profile that no longer exists does not count.
        let groups = groups.filter_map(|(profile, _)| Some(self.entry(profile).ok()?.name.clone()));
        let is_mapped = |m: Option<&Mapped>| matches!(m, Some(Mapped::Identity(own)) if own == id);
        let teams = self.team_identities().into_iter().filter(|(_, m)| is_mapped(*m)).map(|(named, _)| named);
        let teams = sorted(teams).into_iter().map(|n| n.name);
        let mut out: Vec<String> = entries.chain(categories).chain(groups).chain(teams).collect();
        out.sort();
        out.dedup();
        out
    }

    /// Saves an identity, or adds it when `id` is `None`. Returns its id.
    pub fn save_identity(&self, id: Option<&str>, draft: &IdentityDraft) -> Result<String, EditError> {
        if !edit::is_line(&draft.name) {
            return Err(EditError::Invalid("name"));
        }
        if !draft.user.is_empty() && !ssh_config::is_user(&draft.user) {
            return Err(EditError::Invalid("user name"));
        }
        let user = Some(&draft.user).filter(|u| !u.is_empty());
        let Some(id) = id else {
            let vault = self.identity_vault().ok_or(EditError::ReadOnly)?;
            let store = json!({
                "type": "syncedIdentity", "accessScope": null,
                "password": seal(vault, draft.password.strategy()?, &Value::Null)?,
                "sshIdentity": seal(vault, draft.key.strategy(&Value::Null, &vault.dir)?, &Value::Null)?,
                "username": user,
            });
            let id = uuid::Uuid::new_v4().to_string();
            return edit::put(&vault.dir, &id, &draft.name, SYNCED, &store, &rfc3339(now())).map(|()| id);
        };
        let old = self.identity_draft(id).ok_or(EditError::ReadOnly)?;
        let vault = self.vault_of(id).ok_or(EditError::ReadOnly)?;
        let entry = &vault.entries[id];
        let (_, old_key) = open(vault, entry).ok_or(EditError::ReadOnly)?;
        // What does not change is not even encrypted again.
        let password = (old.password != draft.password)
            .then(|| seal(vault, draft.password.strategy()?, &entry.raw["password"]))
            .transpose()?;
        let key = (old.key != draft.key)
            .then(|| seal(vault, draft.key.strategy(&old_key, &vault.dir)?, &entry.raw["sshIdentity"]))
            .transpose()?;
        edit::update_store(&vault.dir, id, &draft.name, |store| {
            if old.user != draft.user {
                store["username"] = json!(user);
            }
            for (field, value) in [("password", password), ("sshIdentity", key)] {
                if let Some(value) = value {
                    store[field] = value;
                }
            }
        })?;
        Ok(id.into())
    }

    /// Deletes an identity that nothing needs.
    pub fn delete_identity(&self, id: &str) -> Result<(), EditError> {
        self.identity_draft(id).ok_or(EditError::ReadOnly)?;
        let users = self.identity_users(id);
        if users.is_empty() { self.delete(id) } else { Err(EditError::InUse(users)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{crypto::tests::KEY_FILE, workspace::Source};

    fn load(dir: &Path) -> Catalog {
        let vault = Vault::load(&Source { dir: dir.into(), writable: true, own: true }).unwrap();
        Catalog::of(Default::default(), vec![vault])
    }

    fn write(dir: &Path, path: &str, text: &str) {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn put(dir: &Path, id: &str, store: Value) {
        write(dir, &format!("stores/{id}/entry.json"), &json!({"name": id, "categoryUuid": "c"}).to_string());
        write(dir, &format!("stores/{id}/store.json"), &store.to_string());
    }

    fn vault() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path(), "vaultversion", "25.4");
        write(temp.path(), "vaultkey", KEY_FILE);
        std::fs::create_dir(temp.path().join(".git")).unwrap();
        temp
    }

    fn draft(password: PasswordDraft, key: KeyDraft) -> IdentityDraft {
        IdentityDraft { name: "Deploy".into(), user: "deploy".into(), password, key }
    }

    #[test]
    fn changes_the_identities() {
        let temp = vault();
        let dir = temp.path();
        write(dir, "data/keys/id", "private");
        write(dir, "data/keys/id.pub", "ssh-ed25519 AAAA me\n");
        let file = "<DATA>/keys/id".to_string();
        let key = KeyDraft::File { file: file.clone(), passphrase: "open sesame".into() };
        let id = load(dir).save_identity(None, &draft(PasswordDraft::Vault("hunter2".into()), key)).unwrap();
        let text = || std::fs::read_to_string(dir.join(format!("stores/{id}/store.json"))).unwrap();
        assert!(!text().contains("inPlace") && !text().contains("keys/id"), "secrets are encrypted");
        let opened = || {
            let c = load(dir);
            let vault = c.vault_of(&id).unwrap();
            open(vault, &vault.entries[&id]).unwrap()
        };
        let read = |strategy: &Value| password::Password::from_strategy(strategy).unwrap().read().unwrap();
        let (secret, key) = opened();
        assert_eq!((read(&secret), read(&key["password"])), ("hunter2".into(), "open sesame".into()));
        assert_eq!((&key["file"], &key["publicKey"]), (&json!(file), &json!("ssh-ed25519 AAAA me")));
        assert_eq!(load(dir).entry(&id).unwrap().category, SYNCED);

        // The secrets are not shown, and stay as they are when something else changes.
        let mut shown = load(dir).identity_draft(&id).unwrap();
        assert!(shown == draft(PasswordDraft::Vault("".into()), KeyDraft::File { file, passphrase: "".into() }));
        let before: Value = serde_json::from_str(&text()).unwrap();
        shown.user = "root".into();
        load(dir).save_identity(Some(&id), &shown).unwrap();
        let mut expected = before;
        expected["username"] = json!("root");
        assert_eq!(text(), crate::json::to_string(&expected));

        shown.password = PasswordDraft::Vault("new".into());
        shown.key = KeyDraft::Agent("ssh-ed25519 BBBB".into());
        load(dir).save_identity(Some(&id), &shown).unwrap();
        assert_eq!((read(&opened().0), &opened().1["type"]), ("new".into(), &json!("sshAgent")));
        assert_eq!(load(dir).entry(&id).unwrap().raw["password"]["secrets"][0]["iteration"], 2);

        for (password, key) in [
            (PasswordDraft::Vault("".into()), KeyDraft::None),
            (PasswordDraft::Other, KeyDraft::None),
            (PasswordDraft::None, KeyDraft::Agent("a\nProxyCommand calc".into())),
            (PasswordDraft::None, KeyDraft::File { file: "<DATA>/../x".into(), passphrase: "".into() }),
        ] {
            assert!(matches!(load(dir).save_identity(None, &draft(password, key)), Err(EditError::Invalid(_))));
        }
    }

    #[test]
    fn keeps_what_is_needed_or_not_understood() {
        let temp = vault();
        let dir = temp.path();
        let custom = json!({"type": "customCommand", "command": "calc"});
        put(dir, "used", json!({"type": "syncedIdentity", "username": "a", "password": custom, "new": 1}));
        put(dir, "default", json!({"type": "syncedIdentity", "username": "b"}));
        put(dir, "role", json!({"type": "syncedIdentity", "accessScope": ["someone"], "username": "c"}));
        put(dir, "many", json!({"type": "multiIdentity", "identities": ["used"]}));
        put(dir, "web", json!({"type": "ssh", "host": "h", "identity": {"type": "ref", "ref": "used"}}));
        let category = json!({"name": "Work", "parentUuid": null, "config": {"defaultIdentityStore": "default"}});
        write(dir, "categories/c/category.json", &category.to_string());

        let list = load(dir).identity_list();
        let list: Vec<_> = list.iter().map(|i| (i.name.as_str(), i.editable, i.supported, i.users.join(","))).collect();
        let expected = [
            ("default", true, true, "Work".into()),
            ("many", false, false, String::new()),
            ("role", false, true, String::new()),
            ("used", true, true, "many,web".into()),
        ];
        assert_eq!(list, expected);
        for id in ["used", "default"] {
            assert!(matches!(load(dir).delete_identity(id), Err(EditError::InUse(_))));
        }
        assert!(matches!(load(dir).delete_identity("role"), Err(EditError::ReadOnly)));

        let mut other = load(dir).identity_draft("used").unwrap();
        assert!(other.password == PasswordDraft::Other);
        other.name = "Renamed".into();
        load(dir).save_identity(Some("used"), &other).unwrap();
        let entry = load(dir);
        let entry = entry.entry("used").unwrap();
        assert_eq!((entry.name.as_str(), &entry.raw["password"], &entry.raw["new"]), ("Renamed", &custom, &json!(1)));

        // With a password of XPipe on the vault, a secret must not go under the weaker key.
        put(dir, "locked", json!({"secrets": [{"principal": "x", "secret": "", "token": ""}]}));
        let secret = draft(PasswordDraft::Vault("p".into()), KeyDraft::None);
        assert!(matches!(load(dir).save_identity(None, &secret), Err(EditError::OtherKey)));
        let id = load(dir).save_identity(None, &draft(PasswordDraft::Prompt, KeyDraft::External)).unwrap();
        assert_eq!(load(dir).entry(&id).unwrap().raw["sshIdentity"], json!({"type": "otherExternal"}));
        load(dir).delete_identity(&id).unwrap();
        assert!(load(dir).entry(&id).is_err());
    }
}
