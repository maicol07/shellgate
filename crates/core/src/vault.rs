use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use serde::Deserialize;
use serde_json::Value;

use crate::{
    catalog::{DEFAULT_CATEGORY, now, rfc3339},
    categories,
    crypto::{KeyError, VaultKey},
    edit::{self, EditError},
    icon,
    paths::{self, PathsError},
    repo::{self, Repository},
    store::Store,
    team::{Team, TeamError},
    tunnel,
    workspace::Source,
};

const OLDEST_VERSION: u32 = 24;
/// The newest format checked against XPipe itself.
const NEWEST_WRITABLE: u32 = 25;

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("no XPipe vault in {}", .0.display())]
    NotFound(PathBuf),
    #[error("the vault was written by XPipe {0}: open it once with XPipe 24 or later to migrate it")]
    TooOld(String),
    #[error("cannot read {}: {source}", path.display())]
    Read { path: PathBuf, source: std::io::Error },
    #[error(transparent)]
    Key(#[from] KeyError),
    #[error(transparent)]
    Paths(#[from] PathsError),
    #[error("{}: {source}", path.display())]
    Team { path: PathBuf, source: TeamError },
}

/// The XPipe version that wrote the vault.
pub fn version(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join("vaultversion")).ok()
}

/// Writes an empty vault in a new folder. It has no repository until [`crate::connect`].
pub fn create(dir: &Path) -> Result<(), EditError> {
    let write = |file: &str, text: &str| paths::write_atomic(&dir.join(file), text);
    write("vaultkey", &VaultKey::new_file())?;
    write(".gitattributes", "* text=auto eol=lf\n")?;
    // XPipe adds its other categories by itself.
    edit::create_category(dir, DEFAULT_CATEGORY, ("Default", categories::ALL, None), &rfc3339(now()))?;
    // The last one: without it the folder is not a vault.
    Ok(write("vaultversion", "25.4")?)
}

fn major(version: &str) -> Option<u32> {
    version.trim().split('.').next()?.parse().ok()
}

pub fn is_writable(version: &str) -> bool {
    major(version).is_some_and(|v| (OLDEST_VERSION..=NEWEST_WRITABLE).contains(&v))
}

/// The entries of an XPipe vault.
pub struct Vault {
    pub writable: bool,
    /// See [`Source::own`].
    pub own: bool,
    /// Present for the vaults shared with [`crate::team`].
    pub team: Option<Team>,
    pub dir: PathBuf,
    pub entries: HashMap<String, Entry>,
    pub categories: HashMap<String, Category>,
    /// Entries that cannot be read: other roles, or damaged files.
    pub unreadable: Vec<String>,
    pub key: VaultKey,
    /// See [`repo::links`].
    pub repositories: BTreeMap<String, Repository>,
    /// See [`tunnel::saved`].
    pub ports: BTreeMap<String, BTreeSet<u16>>,
    /// See [`categories::groups`].
    pub groups: BTreeMap<String, String>,
    /// See [`icon::load`].
    pub icons: BTreeMap<String, Option<icon::Png>>,
}

pub struct Entry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub tags: Vec<String>,
    pub notes: Option<String>,
    pub last_used: Option<String>,
    /// The address of an EC2 instance chosen in XPipe.
    pub address: Option<String>,
    pub type_name: String,
    pub raw: Value,
    pub store: Store,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryFile {
    name: String,
    category_uuid: String,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub name: String,
    /// The first ones, "All connections" and the like, have none.
    #[serde(rename = "parentUuid", default)]
    pub parent: Option<String>,
    #[serde(default)]
    config: Value,
}

impl Category {
    /// The identity for the systems in it that have none. The categories inside follow it, if they have no other.
    pub fn default_identity(&self) -> Option<&str> {
        self.config["defaultIdentityStore"].as_str()
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct StateFile {
    last_used: Option<String>,
    #[serde(default)]
    persistent_state: Value,
}

impl Vault {
    pub fn load(Source { dir, writable, own }: &Source) -> Result<Self, VaultError> {
        let version = version(dir).ok_or_else(|| VaultError::NotFound(dir.clone()))?;
        if major(&version).is_none_or(|v| v < OLDEST_VERSION) {
            return Err(VaultError::TooOld(version.trim().to_string()));
        }
        let team = Team::of(dir).map_err(|source| VaultError::Team { path: dir.clone(), source })?;
        let key = if team.is_some() { VaultKey::NONE } else { VaultKey::load(&dir.join("vaultkey"))? };
        let mut vault = Vault {
            writable: *writable && is_writable(&version),
            own: *own && team.is_none(),
            team,
            dir: dir.clone(),
            entries: HashMap::new(),
            categories: HashMap::new(),
            unreadable: Vec::new(),
            key,
            repositories: repo::links(dir),
            ports: tunnel::saved(dir),
            groups: categories::groups(dir),
            icons: icon::load(dir),
        };
        for (id, path) in children(&dir.join("categories"))? {
            if let Some(category) = read::<Category>(&vault.key, &path.join("category.json")) {
                vault.categories.insert(id, category);
            }
        }
        let stores = children(&dir.join("stores"))?;
        let key = &vault.key;
        // Almost all the time goes in opening the files, a few for each entry.
        let read: Vec<_> = std::thread::scope(|scope| {
            let read = |(id, path): &(String, PathBuf)| (id.clone(), read_entry(key, id, path));
            let parts = stores.chunks(stores.len().div_ceil(READERS).max(1));
            let parts: Vec<_> = parts.map(|p| scope.spawn(move || p.iter().map(read).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|p| p.join().expect("reading an entry does not panic")).collect()
        });
        for (id, entry) in read {
            match entry {
                Some(entry) => drop(vault.entries.insert(id, entry)),
                None => vault.unreadable.push(id),
            }
        }
        Ok(vault)
    }

    /// Hides the other entries.
    pub fn keep(&mut self, wanted: impl Fn(&String) -> bool) {
        self.entries.retain(|id, _| wanted(id));
        self.unreadable.retain(|id| wanted(id));
    }
}

impl Entry {
    pub fn is_production(&self) -> bool {
        self.tags.iter().any(|t| ["prod", "production", "produzione"].contains(&t.to_lowercase().as_str()))
    }
}

/// Threads that read the entries.
const READERS: usize = 8;

fn children(dir: &Path) -> Result<Vec<(String, PathBuf)>, VaultError> {
    let error = |source| VaultError::Read { path: dir.to_path_buf(), source };
    let mut out = Vec::new();
    // Git does not keep the folder of a vault without entries.
    if !dir.exists() {
        return Ok(out);
    }
    for child in std::fs::read_dir(dir).map_err(error)? {
        let path = child.map_err(error)?.path();
        // The ids of XPipe. They end up in commands, so nothing else is accepted.
        let is_id = |n: &&str| !n.starts_with('-') && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if let Some(name) = path.file_name().and_then(|n| n.to_str()).filter(is_id).filter(|_| path.is_dir()) {
            out.push((name.to_string(), path.clone()));
        }
    }
    Ok(out)
}

fn read<T: for<'a> Deserialize<'a>>(key: &VaultKey, file: &Path) -> Option<T> {
    let value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    serde_json::from_value(key.open(value)?).ok()
}

fn read_entry(key: &VaultKey, id: &str, dir: &Path) -> Option<Entry> {
    let file: EntryFile = read(key, &dir.join("entry.json"))?;
    let raw: Value = read(key, &dir.join("store.json"))?;
    let state: StateFile = read(key, &dir.join("state.json")).unwrap_or_default();
    let notes = std::fs::read_to_string(dir.join("notes.md")).ok().filter(|n| !n.trim().is_empty());
    Some(Entry {
        id: id.into(),
        name: file.name,
        category: file.category_uuid,
        tags: file.tags,
        notes,
        last_used: state.last_used,
        address: state.persistent_state.pointer("/address/value").and_then(Value::as_str).map(String::from),
        type_name: raw.get("type")?.as_str()?.to_string(),
        store: Store::deserialize(&raw).ok()?,
        raw,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::Catalog,
        identities::{IdentityDraft, KeyDraft, PasswordDraft},
        password::Password,
        workspace::Workspace,
    };

    #[test]
    fn a_new_vault_takes_connections_and_passwords() {
        let root = tempfile::tempdir().unwrap();
        let (dir, other) = (root.path().join("new"), root.path().join("other"));
        create(&dir).unwrap();
        create(&other).unwrap();
        let key = |dir: &Path| std::fs::read(dir.join("vaultkey")).unwrap();
        assert_ne!(key(&dir), key(&other));
        let load = || Vault::load(&Source { dir: dir.clone(), writable: true, own: true }).unwrap();
        let vault = load();
        assert!(vault.writable && vault.entries.is_empty() && vault.unreadable.is_empty());
        let catalog = Catalog::of(Workspace::default(), vec![vault]);
        assert_eq!(catalog.categories_for(None).iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), [DEFAULT_CATEGORY]);
        let draft = IdentityDraft {
            name: "Me".into(),
            user: "me".into(),
            password: PasswordDraft::Vault("secret".into()),
            key: KeyDraft::None,
        };
        let id = catalog.save_identity(None, &draft).unwrap();
        let vault = load();
        let opened = vault.key.open(vault.entries[&id].raw["password"].clone()).unwrap();
        assert_eq!(Password::from_strategy(&opened).unwrap().read().unwrap(), "secret");
    }
}
