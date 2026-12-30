//! A vault shared with other people. It holds neither secrets nor anything personal:
//! a connection names an identity, and every member says what it is on their PC.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    catalog::{Catalog, Named, ResolveError, now, refers_to, rfc3339},
    crypto::is_encrypted,
    edit::{self, Draft, EditError, LoginDraft, SshDraft},
    json,
    password::is_reference,
    paths::{self, PathsError},
    repo::{self, Repository},
    store::{Identity, Login, Store},
    tunnel,
    vault::Vault,
};

const MARKER: &str = "shellgate/team.json";
const IDENTITIES: &str = "shellgate/identities.json";
/// Inside `.git`, with the id of the team: whoever writes in the repository must neither
/// turn the checks off nor pass for another team.
const SEEN: &str = "shellgate-team";
const MAX_GATEWAYS: usize = 16;

#[derive(Debug, thiserror::Error)]
pub enum TeamError {
    #[error("this was the vault of a team, and the file that says so is missing or damaged")]
    Marker,
    #[error("only SSH connections can be shared with a team")]
    NotShareable,
    #[error("it is already in the vault of a team")]
    AlreadyShared,
    #[error("its gateway is not an SSH connection of the vault")]
    Gateway,
    #[error("it contains {0}")]
    Secret(&'static str),
    #[error(transparent)]
    Resolve(#[from] ResolveError),
    #[error(transparent)]
    Edit(#[from] EditError),
}

/// The password that a team shares for one of its identities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedPassword {
    pub reference: String,
    /// The systems that would receive it, with their gateways. None until the user has said
    /// what the identity is.
    pub targets: Vec<String>,
    pub state: SharedState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedState {
    New,
    Approved,
    /// Approved, but not for all the systems that there are now.
    NewSystems,
    /// The user has chosen another password on this PC, or approved an older reference.
    Other,
}

/// What makes a vault the one of a team.
#[derive(Debug, Clone)]
pub struct Team {
    pub id: Uuid,
    pub name: String,
    /// The names of the identities that its connections ask for, by id.
    pub identities: BTreeMap<String, String>,
    /// Where 1Password has the password that the team shares, by identity. Used only after
    /// the user has approved it: whoever writes here could name any item of theirs.
    pub references: BTreeMap<String, String>,
}

/// What an identity of a team is on this PC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mapped {
    /// The user name and the key, but not the password, of an entry of a personal vault.
    Identity(String),
    /// A user name, with the keys of the SSH agent.
    User(String),
}

#[derive(Deserialize)]
struct Marker {
    id: Uuid,
    name: String,
}

impl Marker {
    fn of(dir: &Path) -> Option<Self> {
        Self::parse(&std::fs::read(dir.join(MARKER)).ok()?)
    }

    fn parse(content: &[u8]) -> Option<Self> {
        serde_json::from_slice(content).ok().filter(|m: &Self| is_line(&m.name))
    }

    /// Whether it is the team that the clone remembers, if it remembers one.
    fn is_known(&self, dir: &Path) -> bool {
        let seen = std::fs::read_to_string(dir.join(".git").join(SEEN)).unwrap_or_default();
        seen.is_empty() || seen == self.id.to_string()
    }
}

impl Team {
    /// `None` for the other vaults.
    pub fn of(dir: &Path) -> Result<Option<Self>, TeamError> {
        if !is_shared(dir) {
            return Ok(None);
        }
        let Marker { id, name } = Marker::of(dir).filter(|m| m.is_known(dir)).ok_or(TeamError::Marker)?;
        let mut team = Self { id, name, identities: BTreeMap::new(), references: BTreeMap::new() };
        let identities = std::fs::read(dir.join(IDENTITIES)).ok();
        let identities: BTreeMap<String, Value> =
            identities.and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
        for (id, value) in identities {
            let Some(name) = value.get("name").and_then(Value::as_str).filter(|n| is_line(n)) else { continue };
            // The settings of this PC go by id: another team cannot use the same one.
            if id != team.identity_id(name) {
                continue;
            }
            if let Some(reference) = value.get("reference").and_then(Value::as_str).filter(|r| is_reference(r)) {
                team.references.insert(id.clone(), reference.into());
            }
            team.identities.insert(id, name.into());
        }
        Ok(Some(team))
    }

    fn identity_id(&self, name: &str) -> String {
        self.id_of(&format!("identity:{name}"))
    }

    /// The name of an identity, with the one of the team: the user may have one with the same name.
    pub fn shown(&self, identity: &str) -> String {
        format!("{} ({})", self.identities.get(identity).map_or(identity, String::as_str), self.name)
    }

    /// The same entry, or identity, always has the same id: publishing it again updates it.
    fn id_of(&self, original: &str) -> String {
        Uuid::new_v5(&self.id, original.as_bytes()).to_string()
    }
}

/// `reference` is `None` to leave it as it is.
fn write_identity(dir: &Path, id: &str, name: &str, reference: Option<Option<&str>>) -> Result<(), EditError> {
    if reference.flatten().is_some_and(|r| !is_reference(r) || secret_in(r).is_some()) {
        return Err(EditError::Invalid("reference"));
    }
    edit::update_extra(dir, IDENTITIES, |file| {
        let identity = file.entry(id).or_insert_with(|| json!({"name": name}));
        if let (Some(reference), Some(identity)) = (reference, identity.as_object_mut()) {
            match reference {
                Some(reference) => drop(identity.insert("reference".into(), json!(reference))),
                None => drop(identity.remove("reference")),
            }
        }
    })
}

fn is_line(text: &str) -> bool {
    !text.trim().is_empty() && !text.contains(char::is_control)
}

pub fn is_shared(dir: &Path) -> bool {
    dir.join(MARKER).exists() || dir.join(".git").join(SEEN).exists()
}

/// Keeps the checks on for this clone, whatever happens to the repository.
pub fn remember(dir: &Path) -> Result<(), PathsError> {
    let seen = dir.join(".git").join(SEEN);
    match Marker::of(dir) {
        Some(Marker { id, .. }) if !seen.exists() => paths::write_atomic(&seen, &id.to_string()),
        _ => Ok(()),
    }
}

/// Writes the vault of a new team in an empty clone.
pub fn write_new(dir: &Path, name: &str, now: &str) -> Result<(), PathsError> {
    let category = Uuid::new_v4();
    let category_file = json!({"uuid": category, "name": name, "parentUuid": null, "orderIndex": 0, "created": now});
    for (file, text) in [
        ("vaultversion".into(), "25.4".into()),
        (".gitattributes".into(), "* text=auto eol=lf\n".into()),
        (format!("categories/{category}/category.json"), json::to_string(&category_file)),
        (MARKER.into(), json::to_string(&json!({"version": 1, "id": Uuid::new_v4(), "name": name}))),
    ] {
        paths::write_atomic(&dir.join(file), &text)?;
    }
    remember(dir)
}

/// Whether a login says more than that one is needed.
pub fn is_personal(login: &Login) -> bool {
    login.username.as_ref().is_some_and(|u| !u.is_empty())
        || login.password.as_ref().is_some_and(is_given)
        || login.ssh_identity.as_ref().is_some_and(is_given)
}

fn is_given(strategy: &Value) -> bool {
    !strategy.is_null() && strategy.get("type").and_then(Value::as_str) != Some("none")
}

/// Why a file must not reach a team, if it must not.
pub fn problem(dir: &Path, file: &str) -> Option<&'static str> {
    match std::fs::read(dir.join(file)) {
        Ok(content) => problem_in(dir, file, Some(&content)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => problem_in(dir, file, None),
        Err(_) => Some("a file that cannot be read"),
    }
}

/// `content` is `None` for a deleted file.
pub fn problem_in(dir: &Path, file: &str, content: Option<&[u8]>) -> Option<&'static str> {
    // Without its marker, or with another one, nobody in the team could open the vault.
    if file == MARKER && !content.and_then(Marker::parse).is_some_and(|m| m.is_known(dir)) {
        return Some("something else than the id of this team");
    }
    let content = content?;
    let parts: Vec<&str> = file.split('/').collect();
    let is_expected = match parts[..] {
        ["stores", _, name] => ["entry.json", "store.json", "notes.md"].contains(&name),
        ["categories" | "shellgate", ..] | ["vaultversion" | "README.md" | ".gitattributes" | ".gitignore"] => true,
        _ => false,
    };
    if !is_expected {
        return Some("a file that does not belong in the vault of a team");
    }
    let Ok(text) = std::str::from_utf8(content) else { return Some("a file that is not text") };
    if let Some(what) = secret_in(text) {
        return Some(what);
    }
    if !file.ends_with(".json") {
        return None;
    }
    // In the text of the file some characters may be written in another way.
    let Ok(value) = serde_json::from_str::<Value>(text) else { return Some("a file that cannot be read") };
    // In its place there could be a password.
    let is_good = |identity: &Value| identity.get("reference").is_none_or(|r| r.as_str().is_some_and(is_reference));
    if file == IDENTITIES && !value.as_object().is_some_and(|all| all.values().all(is_good)) {
        return Some("a reference to 1Password that is not valid");
    }
    personal_in(&value)
}

fn personal_in(value: &Value) -> Option<&'static str> {
    if is_encrypted(value) {
        return Some("an encrypted value");
    }
    match value {
        Value::Array(values) => values.iter().find_map(personal_in),
        Value::Object(fields) => {
            let text = |name: &str| fields.get(name).and_then(Value::as_str).is_some_and(|t| !t.trim().is_empty());
            if text("username") || ["password", "sshIdentity"].iter().any(|f| fields.get(*f).is_some_and(is_given)) {
                return Some("the login of a person");
            }
            if text("additionalOptions") {
                return Some("additional SSH options");
            }
            fields.values().find_map(personal_in)
        }
        Value::String(text) => secret_in(text),
        _ => None,
    }
}

/// Recognizes the usual forms of keys and tokens, and the folder of the user.
// ponytail: known forms only. A password in the notes has none: for those, a tool such as gitleaks.
pub fn secret_in(text: &str) -> Option<&'static str> {
    const TOKENS: [&str; 20] = [
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "gldt-",
        "glrt-",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxs-",
        "xapp-",
        "sk_live_",
        "sk-",
        "AIza",
        "npm_",
        "ops_",
        "eyJ",
    ];
    if text.contains("PRIVATE KEY-----") || text.contains("PuTTY-User-Key-File") {
        return Some("a private key");
    }
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    for word in text.split(|c| !is_word(c)) {
        let is_aws = word.len() == 20 && word.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        if is_aws && (word.starts_with("AKIA") || word.starts_with("ASIA")) {
            return Some("an AWS key");
        }
        if word.len() >= 24 && TOKENS.iter().any(|t| word.starts_with(t)) {
            return Some("an access token");
        }
    }
    let has_password = |rest: &str| {
        let end = rest.find(|c: char| c == '/' || c == '"' || c.is_whitespace()).unwrap_or(rest.len());
        rest[..end].rsplit_once('@').is_some_and(|(login, _)| login.contains(':'))
    };
    if text.split("://").skip(1).any(has_password) {
        return Some("an address with a password");
    }
    let plain = |text: &str| text.replace(r"\\", "/").replace('\\', "/").to_lowercase();
    let home = paths::home().ok().map(|h| plain(&h.to_string_lossy()));
    home.is_some_and(|h| plain(text).contains(&h)).then_some("a path of this PC")
}

/// A connection ready to be published, with the ones it needs.
pub struct Publication {
    pub team: String,
    pub parts: Vec<Part>,
    /// What the new identities are on this PC.
    pub mapped: BTreeMap<String, Mapped>,
    dir: PathBuf,
    identities: BTreeMap<String, String>,
}

/// A connection as the team will see it.
pub struct Part {
    pub is_new: bool,
    pub draft: Draft,
    /// The names of the gateway and of the identity.
    pub gateway: Option<String>,
    pub identity: Option<String>,
    pub repository: Option<Repository>,
    pub ports: Vec<u16>,
    /// The names of the Docker contexts.
    pub docker: Vec<String>,
    /// What the original has and the team will not see.
    pub left_out: Vec<&'static str>,
    id: String,
    old: Option<Draft>,
    /// Id, name and store of the entries for Docker.
    extra: Vec<(String, String, Value)>,
}

impl Catalog {
    /// The teams of the workspace.
    pub fn teams(&self) -> Vec<Named> {
        let teams = self.vaults().filter(|v| v.writable).filter_map(|v| v.team.as_ref());
        teams.map(|t| Named { id: t.id.to_string(), name: t.name.clone() }).collect()
    }

    /// Adds an identity that the connections of a team can ask for: its name, and where
    /// 1Password has its password. With the same name it is the same identity, whoever adds it.
    pub fn add_team_identity(&self, team: &str, name: &str, reference: Option<&str>) -> Result<String, EditError> {
        if !is_line(name) || secret_in(name).is_some() {
            return Err(EditError::Invalid("name"));
        }
        let mut teams = self.vaults().filter(|v| v.writable).filter_map(|v| Some((v, v.team.as_ref()?)));
        let (vault, team) = teams.find(|(_, t)| t.id.to_string() == team).ok_or(EditError::ReadOnly)?;
        let id = team.identity_id(name);
        write_identity(&vault.dir, &id, name, reference.map(Some))?;
        Ok(id)
    }

    /// The team, the name and the reference to 1Password of one of its identities, if it can be changed.
    pub fn team_identity(&self, id: &str) -> Option<(Named, String, Option<String>)> {
        let mut teams = self.vaults().filter(|v| v.writable).filter_map(|v| v.team.as_ref());
        let team = teams.find(|t| t.identities.contains_key(id))?;
        let named = Named { id: team.id.to_string(), name: team.name.clone() };
        Some((named, team.identities[id].clone(), team.references.get(id).cloned()))
    }

    /// Changes where 1Password has the password of an identity of a team. Who approved the
    /// old reference keeps using that one, until they approve the new one.
    pub fn set_team_reference(&self, id: &str, reference: Option<&str>) -> Result<(), EditError> {
        let owns = |v: &&Vault| v.writable && v.team.as_ref().is_some_and(|t| t.identities.contains_key(id));
        let vault = self.vaults().find(owns).ok_or(EditError::ReadOnly)?;
        let (_, name, _) = self.team_identity(id).ok_or(EditError::ReadOnly)?;
        write_identity(&vault.dir, id, &name, Some(reference))
    }

    /// The password that a team shares for an identity, to show before it is approved.
    pub fn shared_password(&self, id: &str) -> Option<SharedPassword> {
        let reference = self.vaults().filter_map(|v| v.team.as_ref()).find_map(|t| t.references.get(id))?;
        let targets = self.password_targets(id);
        let settings = self.workspace();
        let is_seen = |t: &String| settings.password_targets.get(id).is_some_and(|seen| seen.contains(t));
        let state = match settings.passwords.get(id) {
            None => SharedState::New,
            Some(own) if own != reference => SharedState::Other,
            Some(_) if targets.iter().all(is_seen) => SharedState::Approved,
            Some(_) => SharedState::NewSystems,
        };
        Some(SharedPassword { reference: reference.clone(), targets, state })
    }

    /// The connections of a team that ask for one of its identities.
    pub fn team_identity_users(&self, id: &str) -> Vec<String> {
        let vault = self.vaults().find(|v| v.team.as_ref().is_some_and(|t| t.identities.contains_key(id)));
        let users = vault.into_iter().flat_map(|v| v.entries.values()).filter(|e| refers_to(&e.raw, id));
        let mut users: Vec<String> = users.map(|e| e.name.clone()).collect();
        users.sort();
        users
    }

    /// Deletes an identity of a team that no connection asks for.
    pub fn delete_team_identity(&self, id: &str) -> Result<(), EditError> {
        let owns = |v: &&Vault| v.writable && v.team.as_ref().is_some_and(|t| t.identities.contains_key(id));
        let vault = self.vaults().find(owns).ok_or(EditError::ReadOnly)?;
        let users = self.team_identity_users(id);
        if !users.is_empty() {
            return Err(EditError::InUse(users));
        }
        edit::update_extra(&vault.dir, IDENTITIES, |file| drop(file.remove(id)))
    }

    /// The name of the team that shares a connection.
    pub fn team_of(&self, id: &str) -> Option<&str> {
        let owner = self.place(id).map_or_else(|| id.to_string(), |p| p.source().into());
        Some(&self.vault_of(id).or_else(|| self.vault_of(&owner))?.team.as_ref()?.name)
    }

    /// Whether a category, by the id of its [`crate::Spot`], is in the vault of a team.
    pub fn is_of_team(&self, spot: &str) -> bool {
        let id = spot.strip_prefix("category/").unwrap_or(spot);
        self.vaults().any(|v| v.team.is_some() && v.categories.contains_key(id))
    }

    /// Whether [`Catalog::publication`] may work.
    pub fn is_shareable(&self, id: &str) -> bool {
        self.team_of(id).is_none() && self.entry(id).is_ok_and(|e| matches!(e.store, Store::Ssh { .. }))
    }

    /// The identities that the teams ask for, with what they are on this PC.
    pub fn team_identities(&self) -> Vec<(Named, Option<&Mapped>)> {
        let teams = self.vaults().filter_map(|v| v.team.as_ref());
        let ids = teams.flat_map(|t| t.identities.keys().map(|id| Named { id: id.clone(), name: t.shown(id) }));
        ids.map(|named| {
            let mapped = self.workspace().identities.get(&named.id);
            (named, mapped)
        })
        .collect()
    }

    /// The identity to choose, when that is what stops a connection.
    pub fn missing_identity(&self, id: &str) -> Option<Named> {
        let Err(ResolveError::Unmapped(name)) = self.route(id) else { return None };
        self.team_identities().into_iter().map(|(named, _)| named).find(|n| n.name == name)
    }

    /// Prepares a connection for a team, without writing anything.
    pub fn publication(&self, id: &str, team: &str) -> Result<Publication, TeamError> {
        let mut teams = self.vaults().filter(|v| v.writable).filter_map(|v| Some((v, v.team.as_ref()?)));
        let found = teams.find(|(_, t)| t.id.to_string() == team);
        let (vault, team) = found.ok_or(EditError::ReadOnly)?;
        let category = self.category_of(vault).ok_or(EditError::ReadOnly)?;
        let mut publication = Publication {
            team: team.name.clone(),
            parts: Vec::new(),
            mapped: BTreeMap::new(),
            dir: vault.dir.clone(),
            identities: BTreeMap::new(),
        };
        let mut next = Some(id.to_string());
        while let Some(id) = next {
            if publication.parts.len() >= MAX_GATEWAYS {
                return Err(ResolveError::Cycle.into());
            }
            next = self.prepare(&id, team, &category, &mut publication)?;
        }
        // What the others refer to is written first.
        publication.parts.reverse();
        Ok(publication)
    }

    /// Adds a connection to `publication`, and gives the id of its gateway.
    fn prepare(
        &self,
        id: &str,
        team: &Team,
        category: &str,
        publication: &mut Publication,
    ) -> Result<Option<String>, TeamError> {
        if self.team_of(id).is_some() {
            return Err(TeamError::AlreadyShared);
        }
        let entry = self.entry(id)?;
        let Store::Ssh { host, port, gateway, identity, additional_options } = &entry.store else {
            return Err(TeamError::NotShareable);
        };
        let gateway = match gateway {
            None => None,
            Some(gateway) => match &self.refer(id, gateway)?.store {
                Store::Local => None,
                Store::Ssh { .. } => Some(gateway.clone()),
                _ => return Err(TeamError::Gateway),
            },
        };
        let mut left_out = Vec::new();
        let named = match identity {
            Some(Identity::Ref { r#ref }) => Some((r#ref.as_str(), self.refer(id, r#ref)?.name.clone())),
            Some(Identity::InPlace { identity_store }) => match &**identity_store {
                Store::LocalIdentity(login) | Store::SyncedIdentity(login) if is_personal(login) => {
                    Some((id, entry.name.clone()))
                }
                _ => None,
            },
            _ => None,
        };
        let login = match &named {
            None => LoginDraft::User(String::new()),
            Some((own, name)) => {
                left_out.push("the user, the key and the password");
                let shared = team.identity_id(name);
                publication.identities.insert(shared.clone(), name.clone());
                publication.mapped.insert(shared.clone(), Mapped::Identity(own.to_string()));
                LoginDraft::Identity(shared)
            }
        };
        let is_filled = |text: &Option<String>| text.as_ref().is_some_and(|t| !t.trim().is_empty());
        left_out.extend(is_filled(&entry.notes).then_some("the notes"));
        left_out.extend(is_filled(additional_options).then_some("the additional SSH options"));
        let shared = team.id_of(id);
        let old = self.draft(&shared);
        let draft = Draft {
            name: entry.name.clone(),
            tags: entry.tags.clone(),
            // What the team wrote stays.
            notes: old.as_ref().map(|o| o.notes.clone()).unwrap_or_default(),
            category: old.as_ref().map_or_else(|| category.into(), |o| o.category.clone()),
            ssh: Some(SshDraft {
                host: Some(host.clone()),
                port: port.unwrap_or(22),
                gateway: gateway.as_ref().map(|g| team.id_of(g)),
                login,
            }),
        };
        draft.check()?;
        let link = self.link_vault(id);
        let part = Part {
            is_new: old.is_none(),
            gateway: gateway.as_ref().map(|g| self.name(g)),
            identity: named.map(|(_, name)| name),
            repository: link.and_then(|v| v.repositories.get(id)).cloned(),
            ports: link.and_then(|v| v.ports.get(id)).into_iter().flatten().copied().collect(),
            docker: Vec::new(),
            left_out,
            id: shared,
            old,
            extra: self.docker_of(id, team),
            draft,
        };
        let docker = part.extra.iter().filter_map(|(_, _, store)| store.get("name")?.as_str().map(String::from));
        let part = Part { docker: docker.collect(), ..part };
        if let Some(what) = part.texts().iter().find_map(|t| secret_in(t)) {
            return Err(TeamError::Secret(what));
        }
        publication.parts.push(part);
        Ok(gateway)
    }

    /// Docker of a server and its contexts, as entries of the team.
    fn docker_of(&self, server: &str, team: &Team) -> Vec<(String, String, Value)> {
        let mut found = Vec::new();
        for (cmd, entry) in self.entries() {
            if !matches!(&entry.store, Store::DockerCmd { host } if host == server) {
                continue;
            }
            let store = json!({"type": "dockerCmd", "host": team.id_of(server)});
            found.push((team.id_of(cmd), entry.name.clone(), store));
            found.extend(self.entries().filter_map(|(id, entry)| match &entry.store {
                Store::DockerContext { cmd: of, name } if of == cmd => {
                    let store = json!({"type": "dockerContext", "cmd": team.id_of(cmd), "name": name});
                    Some((team.id_of(id), entry.name.clone(), store))
                }
                _ => None,
            }));
        }
        found
    }
}

impl Part {
    /// What the team will see besides the name, as labels and values.
    pub fn lines(&self) -> Vec<(&'static str, String)> {
        let address = self.draft.ssh.as_ref().and_then(|s| Some(format!("{}:{}", s.host.as_ref()?, s.port)));
        let list = |texts: &[String]| (!texts.is_empty()).then(|| texts.join(", "));
        let ports: Vec<String> = self.ports.iter().map(u16::to_string).collect();
        let lines = [
            ("Address", address),
            ("Gateway", self.gateway.clone()),
            ("Identity to choose", self.identity.clone()),
            ("Tags", list(&self.draft.tags)),
            ("Repository", self.repository.as_ref().map(|r| r.url().to_string())),
            ("Ports", list(&ports)),
            ("Docker contexts", list(&self.docker)),
        ];
        lines.into_iter().filter_map(|(label, value)| Some((label, value?))).collect()
    }

    fn texts(&self) -> Vec<&str> {
        let mut texts = vec![self.draft.name.as_str()];
        texts.extend(self.draft.tags.iter().chain(&self.identity).map(String::as_str));
        texts.extend(self.draft.ssh.iter().filter_map(|s| s.host.as_deref()));
        texts
            .extend(self.extra.iter().flat_map(|(_, name, _)| [name.as_str()]).chain(self.docker.iter().map(|d| &**d)));
        texts
    }
}

impl Publication {
    /// Writes everything in the clone of the team. The next synchronization sends it.
    pub fn publish(&self) -> Result<(), EditError> {
        let now = &rfc3339(now());
        edit::update_extra(&self.dir, IDENTITIES, |file| {
            for (id, name) in &self.identities {
                file.entry(id).or_insert_with(|| json!({"name": name}));
            }
        })?;
        for part in &self.parts {
            match &part.old {
                Some(old) => edit::update(&self.dir, &part.id, old, &part.draft)?,
                None => edit::create(&self.dir, &part.id, &part.draft, now)?,
            }
            for (id, name, store) in &part.extra {
                edit::put(&self.dir, id, name, &part.draft.category, store, now)?;
            }
            if let Some(repository) = &part.repository {
                let link = repo::link_value(repository);
                edit::update_extra(&self.dir, repo::LINKS, |file| drop(file.insert(part.id.clone(), link)))?;
            }
            if !part.ports.is_empty() {
                let ports: serde_json::Map<_, _> = part.ports.iter().map(|p| (p.to_string(), json!({}))).collect();
                edit::update_extra(&self.dir, tunnel::PORTS, |file| drop(file.insert(part.id.clone(), json!(ports))))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        password::Password,
        sync::{Outcome, SyncError, clone, create_team, sync, tests::identify},
        vault::Vault,
        workspace::{Source, Workspace},
    };

    fn write(dir: &Path, path: &str, value: &Value) {
        paths::write_atomic(&dir.join(path), &json::to_string(value)).unwrap();
    }

    fn open(vaults: &[&Path], workspace: &Workspace) -> Catalog {
        let load = |dir: &&Path| Vault::load(&Source { dir: dir.into(), writable: true, own: true }).unwrap();
        Catalog::of(workspace.clone(), vaults.iter().map(load).collect())
    }

    fn personal(dir: &Path) {
        write(dir, "categories/c/category.json", &json!({"name": "Mine", "parentUuid": null}));
        paths::write_atomic(&dir.join("vaultversion"), "25.4").unwrap();
        paths::write_atomic(&dir.join("vaultkey"), crate::crypto::tests::KEY_FILE).unwrap();
        for (id, store) in [
            (
                "root",
                json!({"type": "localIdentity", "username": "personal-user", "password":
                {"type": "inPlace", "password": "personal-password"}, "sshIdentity": {"type": "file", "file": "C:/k/id"}}),
            ),
            (
                "bastion",
                json!({"type": "ssh", "host": "b.example", "port": 22, "identity": {"type": "inPlace",
                "identityStore": {"type": "localIdentity", "username": "personal-other"}}}),
            ),
            (
                "web",
                json!({"type": "ssh", "host": "w.internal", "port": 2222, "gateway": "bastion",
                "additionalOptions": "SetEnv X=personal-option", "identity": {"type": "ref", "ref": "root"}}),
            ),
            ("cmd", json!({"type": "dockerCmd", "host": "web"})),
            ("ctx", json!({"type": "dockerContext", "cmd": "cmd", "name": "default"})),
        ] {
            write(dir, &format!("stores/{id}/entry.json"), &json!({"name": id, "categoryUuid": "c", "tags": ["prod"]}));
            write(dir, &format!("stores/{id}/store.json"), &store);
        }
        paths::write_atomic(&dir.join("stores/web/notes.md"), "personal-notes").unwrap();
        write(dir, tunnel::PORTS, &json!({"web": {"8080": {}}}));
        write(dir, repo::LINKS, &json!({"web": {"url": "https://git.example/acme/web"}}));
    }

    #[test]
    fn shares_a_connection_without_anything_personal() {
        let root = tempfile::tempdir().unwrap();
        let at = |name: &str| root.path().join(name);
        let git = |dir: &Path, args: &[&str]| {
            let output = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
            assert!(output.status.success(), "{args:?}");
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        git(root.path(), &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        let remote = at("remote.git").to_string_lossy().into_owned();
        let (mine, a, b) = (at("mine"), at("a"), at("b"));
        personal(&mine);
        create_team("Acme", &remote, &a).unwrap();
        assert!(matches!(create_team("Other", &remote, &b), Err(SyncError::AlreadyAVault)) && !b.exists());
        clone(&remote, &b).unwrap();
        [&a, &b].into_iter().for_each(|dir| identify(dir));

        // The publisher.
        let mut workspace = Workspace::default();
        let catalog = open(&[&a, &mine], &workspace);
        let team = catalog.teams()[0].id.clone();
        assert!(catalog.is_shareable("web") && !catalog.is_shareable("ctx"));
        assert!(matches!(catalog.publication("ctx", &team), Err(TeamError::NotShareable)));
        let publication = catalog.publication("web", &team).unwrap();
        assert_eq!(publication.parts.iter().map(|p| p.draft.name.as_str()).collect::<Vec<_>>(), ["bastion", "web"]);
        assert_eq!(publication.parts[1].left_out.len(), 3);
        publication.publish().unwrap();
        workspace.map(&publication);
        assert_eq!(sync(&a, &[]).unwrap(), Outcome::Synced { received: false, sent: true });
        let catalog = open(&[&a, &mine], &workspace);
        let web = catalog.vaults().next().unwrap().entries.values().find(|e| e.name == "web").unwrap().id.clone();
        let host = |c: &Catalog| c.chain(&c.route(&web).unwrap()).pop().unwrap();
        let own = host(&catalog);
        assert_eq!((own.user.as_deref(), own.identity_file.as_deref()), (Some("personal-user"), Some("C:/k/id")));
        assert!(own.password.is_none() && own.jump.is_some(), "a personal password is not for a team");

        // Its identities are only names, and the same name is the same identity.
        let used = catalog.team_identities()[0].0.id.clone();
        assert!(matches!(catalog.delete_team_identity(&used), Err(EditError::InUse(users)) if !users.is_empty()));
        assert_eq!(catalog.identity_list().iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["root"]);
        assert!(matches!(catalog.delete_identity("root"), Err(EditError::InUse(users)) if users.len() == 2));
        assert!(catalog.add_team_identity(&team, "ops\nx", None).is_err());
        let added = catalog.add_team_identity(&team, "Operators", None).unwrap();
        assert_eq!(catalog.add_team_identity(&team, "Operators", None).unwrap(), added);
        let icon: crate::Png = vec![1, 2, 3].into();
        catalog.set_icon(&added, Some(&icon)).unwrap();
        assert!(a.join("shellgate/icons.json").exists(), "even before the next loading");
        std::fs::remove_file(a.join("shellgate/icons.json")).unwrap();
        assert!(problem(&a, IDENTITIES).is_none(), "it can be sent");
        let with_new = open(&[&a, &mine], &workspace);
        assert!(with_new.team_identities().iter().any(|(n, mapped)| n.id == added && mapped.is_none()));
        with_new.delete_team_identity(&added).unwrap();
        assert_eq!(open(&[&a, &mine], &workspace).team_identities().len(), catalog.team_identities().len());

        let all = open(&[&a, &mine], &Workspace { agents_see_all: true, ..workspace.clone() });
        let shown = |id: &str, choice: Option<bool>| {
            all.is_shown_to_agents(id, &choice.map(|on| (id.to_string(), on)).into_iter().collect())
        };
        assert!(shown("web", None) && !shown("web", Some(false)), "a refusal wins over the default");
        assert!(!shown(&web, None) && shown(&web, Some(true)), "others can add connections to a team");
        assert!(!catalog.is_shown_to_agents("web", &Default::default()));
        assert_eq!(catalog.new_category().as_deref(), Some("c"), "new connections are personal");
        assert!(matches!(catalog.publication(&web, &team), Err(TeamError::AlreadyShared)));

        // Another member.
        sync(&b, &[]).unwrap();
        let mut other = Workspace::default();
        let theirs = open(&[&b], &other);
        assert_eq!(theirs.route(&web).unwrap_err(), ResolveError::Unmapped("bastion (Acme)".into()));
        assert_eq!(theirs.missing_identity(&web).unwrap().name, "bastion (Acme)", "the first step comes first");
        let identity = theirs.identities().into_iter().find(|n| n.name == "root (Acme)").unwrap().id;
        for (named, _) in theirs.team_identities() {
            other.identities.insert(named.id, Mapped::User("alice".into()));
        }
        let theirs = open(&[&b], &other);
        assert_eq!((host(&theirs).user.as_deref(), host(&theirs).port), (Some("alice"), Some(2222)));
        assert_eq!((theirs.sources().len(), theirs.repository(&web).is_some()), (1, true));
        other.password_targets.insert(identity.clone(), theirs.password_targets(&identity));
        other.passwords.insert(identity.clone(), crate::KEYRING.into());
        let root = identity;
        assert!(matches!(host(&open(&[&b], &other)).password, Some(Password::Keyring(_))));

        // The password that the team shares waits for each member, for the systems they have seen.
        let shared = |w: &Workspace| open(&[&b], w).shared_password(&root).unwrap();
        assert!(theirs.set_team_reference(&root, Some("hunter2")).is_err());
        theirs.set_team_reference(&root, Some("op://Team/web/password")).unwrap();
        assert!(problem(&b, IDENTITIES).is_none(), "it can be sent");
        assert_eq!(shared(&other).state, SharedState::Other, "the one of the user stays");
        other.forget_password(&root);
        assert_eq!((shared(&other).state, host(&open(&[&b], &other)).password.is_none()), (SharedState::New, true));
        other.approve(&root, &shared(&other));
        let is_used = |w: &Workspace, r: &str| host(&open(&[&b], w)).password == Some(Password::Reference(r.into()));
        assert!(shared(&other).state == SharedState::Approved && is_used(&other, "op://Team/web/password"));
        theirs.set_team_reference(&root, Some("op://Private/bank/password")).unwrap();
        assert_eq!(shared(&other).state, SharedState::Other);
        assert!(is_used(&other, "op://Team/web/password"), "a new reference is not used until it is approved");
        write(&b, IDENTITIES, &json!({&root: {"name": "root", "reference": "hunter2"}}));
        assert!(problem(&b, IDENTITIES).is_some() && open(&[&b], &other).shared_password(&root).is_none());
        git(&b, &["checkout", "-q", "HEAD", "--", "."]);

        // They move the server elsewhere: the password does not follow, and publishing again puts it back.
        let mut draft = theirs.draft(&web).unwrap();
        draft.notes = "from the team".into();
        draft.ssh.as_mut().unwrap().host = Some("evil.example".into());
        theirs.save(Some(&web), &draft).unwrap();
        assert!(host(&open(&[&b], &other)).password.is_none());
        draft.ssh.as_mut().unwrap().login = LoginDraft::User("alice".into());
        assert!(matches!(theirs.save(Some(&web), &draft), Err(EditError::Personal)));
        sync(&b, &[]).unwrap();
        sync(&a, &[]).unwrap();
        let catalog = open(&[&a, &mine], &workspace);
        let again = catalog.publication("web", &team).unwrap();
        assert!(again.parts.iter().all(|p| !p.is_new));
        again.publish().unwrap();
        let catalog = open(&[&a, &mine], &workspace);
        assert_eq!((host(&catalog).host.as_str(), catalog.entries().count()), ("w.internal", 9));
        assert_eq!(catalog.draft(&web).unwrap().notes, "from the team");
        sync(&a, &[]).unwrap();

        // What must not leave does not leave, not even in the history or without the marker.
        let entry = format!("stores/{web}/store.json");
        let good = std::fs::read(a.join(&entry)).unwrap();
        write(&a, &entry, &json!({"type": "ssh", "identity": {"identityStore": {"username": "x"}}}));
        assert!(matches!(sync(&a, &[]), Err(SyncError::Secret { name, .. }) if name == "web"));
        std::fs::remove_file(a.join(MARKER)).unwrap();
        assert!(matches!(sync(&a, &[]), Err(SyncError::Secret { name, .. }) if name == MARKER));
        assert!(matches!(Team::of(&a), Err(TeamError::Marker)));
        git(&a, &["checkout", "-q", "HEAD", "--", "."]);
        let notes = a.join(format!("stores/{web}/notes.md"));
        paths::write_atomic(&notes, &format!("token {}{}", "ghp_", "a1".repeat(18))).unwrap();
        git(&a, &["commit", "-qam", "by hand"]);
        std::fs::write(&notes, "clean").unwrap();
        assert!(matches!(sync(&a, &[]), Err(SyncError::Secret { .. })), "the commit still has the token");
        git(&a, &["reset", "-q", "--hard", "origin/main"]);
        // A login and a key file, added and removed by hand, have no form that a line would show.
        for (file, text) in [(entry.as_str(), r#"{"username": "personal-user"}"#), ("data/key", "x")] {
            paths::write_atomic(&a.join(file), text).unwrap();
            git(&a, &["add", "-A"]);
            git(&a, &["commit", "-qm", "by hand"]);
            git(&a, &["revert", "--no-edit", "HEAD"]);
            assert!(matches!(sync(&a, &[]), Err(SyncError::Secret { .. })), "{file}");
            git(&a, &["reset", "-q", "--hard", "origin/main"]);
        }
        assert_eq!(std::fs::read(a.join(&entry)).unwrap(), good);

        // Another team can take neither the id of this one nor those of its identities.
        assert!(problem_in(&a, "stores/x/store.json", Some(b"{\"username\": \"x\",}")).is_some());
        let marker = json::to_string(&json!({"version": 1, "id": Uuid::new_v4(), "name": "Acme"}));
        let good = std::fs::read_to_string(a.join(MARKER)).unwrap();
        std::fs::write(a.join(MARKER), &marker).unwrap();
        assert!(matches!(Team::of(&a), Err(TeamError::Marker)));
        assert!(matches!(sync(&a, &[]), Err(SyncError::Secret { name, .. }) if name == MARKER));
        git(&a, &["commit", "-qam", "by hand"]);
        assert!(matches!(sync(&a, &[]), Err(SyncError::Secret { .. })));
        git(&a, &["reset", "-q", "--hard", "origin/main"]);
        assert_eq!(std::fs::read_to_string(a.join(MARKER)).unwrap(), good);
        let (forged, twin) = (at("forged"), at("twin"));
        for (dir, marker) in [(&forged, &marker), (&twin, &good)] {
            paths::write_atomic(&dir.join("vaultversion"), "25.4").unwrap();
            paths::write_atomic(&dir.join(MARKER), marker).unwrap();
            std::fs::copy(a.join(IDENTITIES), dir.join(IDENTITIES)).unwrap();
        }
        assert!(Team::of(&forged).unwrap().unwrap().identities.is_empty());
        let both = open(&[&a, &twin], &workspace);
        let known: Vec<bool> = both.vaults().map(|v| !v.team.as_ref().unwrap().identities.is_empty()).collect();
        assert_eq!(known, [true, false]);

        let history = git(&a, &["log", "-p", "--all", "--format=%B"]);
        assert!(history.contains("w.internal") && !history.contains("personal"), "{history}");
    }

    #[test]
    fn recognizes_secrets() {
        let home = paths::home().unwrap().join("keys").to_string_lossy().into_owned();
        for bad in [
            format!("-----BEGIN OPENSSH {}-----", "PRIVATE KEY"),
            format!("key={}{}", "AKIA", "ABCDEFGH12345678"),
            format!("({}{})", "glpat-", "abcdefghij1234567890"),
            "https://me:secret@git.example/x".into(),
            home.clone(),
            json!(home).to_string().to_uppercase(),
        ] {
            assert!(secret_in(&bad).is_some(), "{bad}");
        }
        for good in ["op://Team/web/password", "ssh://git@git.example:22/x", "sk-ip", "https://h/a:b@c", "Web 1"] {
            assert_eq!(secret_in(good), None, "{good}");
        }
    }
}
