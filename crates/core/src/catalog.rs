use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use serde_json::Value;

use crate::{
    edit::{self, Draft, EditError, LoginDraft, SshDraft},
    hop::{Hop, Route},
    password::Password,
    paths::{self, PathsError},
    ssh_config::{self, Host},
    store::{Identity, Login, Store},
    sync,
    vault::{Entry, Vault, VaultError},
    workspace::Workspace,
};

const MAX_DEPTH: usize = 16;
const LOCAL_SHELLS: [&str; 3] = ["powershell", "pwsh", "cmd"];
/// The category "Default" of every XPipe vault.
const DEFAULT_CATEGORY: &str = "97458c07-75c0-4f9d-a06e-92d8cdf67c40";
/// Prefix of the ids of hosts that exist only in `~/.ssh/config`.
const CONFIG_PREFIX: &str = "ssh-config:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Server,
    Container,
    Kubernetes,
    Aws,
    Local,
    Shell,
    Other,
}

/// A connection as shown to the user.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub group: String,
    pub detail: String,
    /// The systems crossed to get there, this one included.
    pub path: Vec<String>,
    pub tags: Vec<String>,
    pub notes: Option<String>,
    /// Seconds since the Unix epoch.
    pub last_used: Option<u64>,
    /// Tagged as production, or running on a system that is.
    pub production: bool,
    /// Whether [`Catalog::draft`] and [`Catalog::delete`] work.
    pub editable: bool,
    /// Why the connection cannot be opened, if it cannot.
    pub blocked: Option<ResolveError>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize)]
#[serde(tag = "reason", content = "detail", rename_all = "camelCase")]
pub enum ResolveError {
    #[error("connections of type {0} cannot be opened yet")]
    Unsupported(String),
    #[error("it uses a setting that is not supported yet: {0}")]
    UnsupportedOption(&'static str),
    #[error("it refers to a connection that is missing or not readable")]
    MissingReference,
    #[error("its parent connections form a cycle")]
    Cycle,
    #[error("its {0} contains characters that are not allowed")]
    Unsafe(&'static str),
    #[error("it refers to a connection of another vault")]
    OtherVault,
}

#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    #[error("no connection matches \"{0}\"")]
    NotFound(String),
    #[error("\"{query}\" matches several connections:\n{}", names.join("\n"))]
    Ambiguous { query: String, names: Vec<String> },
}

/// An identity of the vault, to choose from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub id: String,
    pub name: String,
}

/// The vaults of a workspace together with the hosts of `~/.ssh/config`.
pub struct Catalog {
    workspace: Workspace,
    /// No entry is in more than one of them.
    vaults: Vec<Vault>,
    aliases: HashMap<String, String>,
    config_hosts: Vec<String>,
    recent: HashMap<String, u64>,
}

impl Catalog {
    pub fn load(workspace: &Workspace) -> Result<Self, VaultError> {
        let config = std::fs::read_to_string(paths::home()?.join(".ssh").join("config")).unwrap_or_default();
        let recent = std::fs::read(paths::data_dir()?.join("recent.json"))
            .ok()
            .and_then(|r| serde_json::from_slice(&r).ok())
            .unwrap_or_default();
        let mut vaults: Vec<Vault> = Vec::new();
        for source in workspace.sources()? {
            let mut vault = Vault::load(&source)?;
            if !source.writable && !vaults.is_empty() {
                // What XPipe synchronizes comes from the clones, deletions included.
                let synced = sync::tracked_entries(&source.dir);
                vault.keep(|id| !synced.contains(id));
            }
            vault.keep(|id| !vaults.iter().any(|v| v.entries.contains_key(id)));
            vaults.push(vault);
        }
        Ok(Self::new(workspace.clone(), vaults, &config, recent))
    }

    fn new(workspace: Workspace, vaults: Vec<Vault>, user_config: &str, recent: HashMap<String, u64>) -> Self {
        let config_hosts = ssh_config::host_names(user_config);
        let aliases = aliases(vaults.iter().flat_map(|v| &v.entries), &config_hosts);
        Self { workspace, vaults, aliases, config_hosts, recent }
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn unreadable(&self) -> usize {
        self.vaults.iter().map(|v| v.unreadable.len()).sum()
    }

    fn entries(&self) -> impl Iterator<Item = (&String, &Entry)> {
        self.vaults.iter().flat_map(|v| &v.entries)
    }

    /// Every connection worth showing, sorted by group and name.
    pub fn items(&self) -> Vec<Item> {
        let known: Vec<&str> = self
            .entries()
            .filter_map(|(_, e)| match &e.store {
                Store::SshConfigHost { host_entry, .. } => Some(host_entry.name.as_str()),
                _ => None,
            })
            .collect();
        let hosts = self.config_hosts.iter().filter(|h| !known.contains(&h.as_str()));
        let mut items: Vec<Item> = self
            .entries()
            .filter_map(|(id, entry)| self.item(id, entry))
            .chain(hosts.map(|h| self.config_item(h)))
            .collect();
        items.sort_by_cached_key(|i| (i.kind, i.group.to_lowercase(), i.name.to_lowercase(), i.id.clone()));
        items
    }

    pub fn find(&self, query: &str) -> Result<Item, LookupError> {
        let mut items = self.items();
        let lower = query.to_lowercase();
        if let Some(i) = items.iter().position(|i| i.id == query) {
            return Ok(items.swap_remove(i));
        }
        let mut found: Vec<Item> = items.iter().filter(|i| i.name.to_lowercase() == lower).cloned().collect();
        if found.is_empty() {
            found = items.into_iter().filter(|i| i.name.to_lowercase().contains(&lower)).collect();
        }
        match found.len() {
            0 => Err(LookupError::NotFound(query.into())),
            1 => Ok(found.remove(0)),
            _ => Err(LookupError::Ambiguous {
                query: query.into(),
                names: found.iter().take(20).map(|i| format!("  {}  {} ({})", i.id, i.name, i.group)).collect(),
            }),
        }
    }

    pub fn route(&self, id: &str) -> Result<Route, ResolveError> {
        match id.strip_prefix(CONFIG_PREFIX) {
            Some(host) => Ok(Route { hops: vec![Hop::Ssh { alias: host.into() }], ..Default::default() }),
            None => self.resolve(id, 0),
        }
    }

    /// Writes the SSH hosts of the vault and returns the file to pass to `ssh -F`.
    pub fn write_ssh_config(&self) -> Result<std::path::PathBuf, PathsError> {
        let dir = self.workspace.state_dir()?;
        let hosts_file = self.write_hosts(&dir)?;
        let mut includes = vec![slashes(&hosts_file)];
        let home = paths::home()?;
        includes.extend(self.entries().filter_map(|(_, e)| match &e.store {
            Store::SshConfig { config_file: Some(file) } if is_own_config(file, &home) => {
                Some(slashes(Path::new(file)))
            }
            _ => None,
        }));
        includes.push(slashes(&home.join(".ssh").join("config")));
        // `Match all` ends the block opened by the previous file.
        let text: String = includes.iter().map(|f| format!("Match all\nInclude \"{f}\"\n")).collect();
        let file = dir.join("ssh_config");
        paths::write_atomic(&file, &text)?;
        Ok(file)
    }

    /// Writes only the hosts, for an `Include` in the user's own configuration.
    pub fn export_hosts(&self) -> Result<std::path::PathBuf, PathsError> {
        self.write_hosts(&paths::data_dir()?)
    }

    fn write_hosts(&self, dir: &Path) -> Result<std::path::PathBuf, PathsError> {
        let file = dir.join("hosts.conf");
        paths::write_atomic(&file, &ssh_config::render(&self.ssh_hosts()))?;
        Ok(file)
    }

    // ponytail: two launches in the same instant can lose one timestamp, harmless here.
    pub fn mark_used(&mut self, id: &str) -> Result<(), PathsError> {
        self.recent.insert(id.into(), now());
        let sorted: BTreeMap<_, _> = self.recent.iter().collect();
        let text = serde_json::to_string(&sorted).expect("a map of numbers serializes");
        paths::write_atomic(&paths::data_dir()?.join("recent.json"), &text)
    }

    pub fn name(&self, id: &str) -> String {
        self.entry(id).map_or_else(|_| id.trim_start_matches(CONFIG_PREFIX).into(), |e| e.name.clone())
    }

    /// The connection behind a host of the generated SSH configuration.
    pub fn alias_name(&self, alias: &str) -> String {
        self.aliases.iter().find(|(_, a)| *a == alias).map_or_else(|| alias.into(), |(id, _)| self.name(id))
    }

    fn vault_of(&self, id: &str) -> Option<&Vault> {
        self.vaults.iter().find(|v| v.entries.contains_key(id))
    }

    fn entry(&self, id: &str) -> Result<&Entry, ResolveError> {
        self.vaults.iter().find_map(|v| v.entries.get(id)).ok_or(ResolveError::MissingReference)
    }

    /// The entry `id`, as seen by the entry `from`.
    ///
    /// Whoever writes to a shared vault must not reach the connections and the
    /// identities of another one.
    fn refer(&self, from: &str, id: &str) -> Result<&Entry, ResolveError> {
        match (self.vault_of(from), self.vault_of(id)) {
            (Some(a), Some(b)) if std::ptr::eq(a, b) || (a.own && b.own) => self.entry(id),
            (_, None) => Err(ResolveError::MissingReference),
            _ => Err(ResolveError::OtherVault),
        }
    }

    fn resolve(&self, id: &str, depth: usize) -> Result<Route, ResolveError> {
        if depth > MAX_DEPTH {
            return Err(ResolveError::Cycle);
        }
        let entry = self.entry(id)?;
        let parent = |parent: &String| self.refer(id, parent).and_then(|_| self.resolve(parent, depth + 1));
        match &entry.store {
            Store::Local => Ok(Route::default()),
            Store::Ssh { .. } => {
                self.ssh_host(id, entry, depth)?;
                Ok(Route { hops: vec![Hop::Ssh { alias: self.aliases[id].clone() }], ..Default::default() })
            }
            Store::SshConfigHost { config, host_entry } => {
                if let Store::SshConfig { config_file: Some(file) } = &self.refer(id, config)?.store
                    && !paths::home().is_ok_and(|home| is_own_config(file, &home))
                {
                    return Err(ResolveError::UnsupportedOption("an SSH configuration outside ~/.ssh"));
                }
                let alias = checked("host name", &host_entry.name, ssh_config::is_host)?;
                Ok(Route { hops: vec![Hop::Ssh { alias }], ..Default::default() })
            }
            Store::Docker { context, container_name } => {
                let Store::DockerContext { cmd, name } = &self.refer(id, context)?.store else {
                    return Err(ResolveError::MissingReference);
                };
                let Store::DockerCmd { host } = &self.refer(id, cmd)?.store else {
                    return Err(ResolveError::MissingReference);
                };
                let mut route = parent(host)?;
                route.hops.push(Hop::Docker {
                    context: safe("Docker context", name)?,
                    container: safe("container name", container_name)?,
                });
                Ok(route)
            }
            Store::Wsl { host, distribution, identity } => {
                let host = match &self.refer(id, host)?.store {
                    Store::WslCmd { host } => host,
                    _ => host,
                };
                let mut route = parent(host)?;
                if !route.hops.is_empty() {
                    return Err(ResolveError::UnsupportedOption("WSL on a remote system"));
                }
                let user = self.login(id, identity.as_ref())?.and_then(|(_, l)| l.username.clone());
                let user = user.map(|u| checked("user name", &u, ssh_config::is_user)).transpose()?;
                route.hops.push(Hop::Wsl { distribution: safe("distribution name", distribution)?, user });
                Ok(route)
            }
            Store::ShellEnvironment { host, shell, elevated, user, commands, scripts } => {
                for (option, value) in [("user", user), ("startup commands", commands), ("scripts", scripts)] {
                    if value.as_ref().is_some_and(is_set) {
                        return Err(ResolveError::UnsupportedOption(option));
                    }
                }
                let mut route = parent(host)?;
                route.elevated |= elevated.unwrap_or(false);
                if route.elevated && route.hops.is_empty() {
                    return Err(ResolveError::UnsupportedOption("elevation on Windows"));
                }
                if let Some(shell) = shell {
                    // On this PC the shell is a local program, and the vault may come from someone else.
                    if route.hops.is_empty() && !LOCAL_SHELLS.contains(&shell.as_str()) {
                        return Err(ResolveError::UnsupportedOption("a local shell other than cmd and PowerShell"));
                    }
                    route.shell = Some(vec![safe("shell", shell)?]);
                }
                Ok(route)
            }
            _ => Err(ResolveError::Unsupported(entry.type_name.clone())),
        }
    }

    /// The login of the entry `id`, and the id that local settings use for it.
    fn login<'a>(
        &'a self,
        id: &'a str,
        identity: Option<&'a Identity>,
    ) -> Result<Option<(&'a str, &'a Login)>, ResolveError> {
        let (id, store) = match identity {
            None => return Ok(None),
            Some(Identity::Ref { r#ref }) => (r#ref.as_str(), &self.refer(id, r#ref)?.store),
            Some(Identity::InPlace { identity_store }) => (id, &**identity_store),
            Some(Identity::Other) => return Err(ResolveError::UnsupportedOption("identity type")),
        };
        match store {
            Store::LocalIdentity(login) | Store::SyncedIdentity(login) => Ok(Some((id, login))),
            _ => Err(ResolveError::UnsupportedOption("identity type")),
        }
    }

    fn ssh_host(&self, id: &str, entry: &Entry, depth: usize) -> Result<Host, ResolveError> {
        let Store::Ssh { host, port, gateway, identity, additional_options } = &entry.store else {
            return Err(ResolveError::MissingReference);
        };
        if additional_options.as_ref().is_some_and(|o| !o.trim().is_empty()) {
            return Err(ResolveError::UnsupportedOption("additional SSH options"));
        }
        let jump = match gateway {
            None => None,
            Some(gateway) => match self.refer(id, gateway).and_then(|_| self.resolve(gateway, depth + 1))? {
                Route { hops, shell: None, elevated: false } => match hops.as_slice() {
                    [] => None,
                    [Hop::Ssh { alias }] => Some(alias.clone()),
                    _ => return Err(ResolveError::UnsupportedOption("a gateway that is not an SSH host")),
                },
                _ => return Err(ResolveError::UnsupportedOption("a gateway that is not an SSH host")),
            },
        };
        let login = self.login(id, identity.as_ref())?;
        let user = login
            .and_then(|(_, l)| l.username.as_deref())
            .filter(|u| !u.is_empty())
            .map(|u| checked("user name", u, ssh_config::is_user))
            .transpose()?;
        let key = login.map(|(id, l)| self.key(id, l)).transpose()?.unwrap_or_default();
        let settings = &self.workspace;
        let host = checked("host name", host, ssh_config::is_host)?;
        let target = target(user.as_deref(), &host, *port);
        let agent = login.and_then(|(id, _)| settings.agents.get(id)).or(settings.agent.as_ref());
        Ok(Host {
            alias: self.aliases[id].clone(),
            host,
            port: *port,
            user,
            identity_file: key.file,
            passphrase: key.passphrase,
            agent: agent.map(|a| checked("agent pipe", a, ssh_config::is_pipe)).transpose()?,
            password: login.and_then(|(id, l)| self.password(id, l, &target)),
            jump,
        })
    }

    /// What `ssh` needs to know about the key of a login.
    fn key(&self, id: &str, login: &Login) -> Result<Key, ResolveError> {
        let Some(strategy) = login.ssh_identity.clone().filter(|i| !i.is_null()) else { return Ok(Key::default()) };
        let vault = self.vault_of(id).ok_or(ResolveError::MissingReference)?;
        let strategy = vault.key.open(strategy).ok_or(ResolveError::MissingReference)?;
        let text = |name: &str| strategy.get(name).and_then(Value::as_str);
        match text("type") {
            Some("none" | "passwordManagerAgent" | "otherExternal") => Ok(Key::default()),
            // With its public half, `ssh` asks the agent for this key only.
            Some("sshAgent") => match text("publicKey").filter(|k| !k.trim().is_empty()) {
                None => Ok(Key::default()),
                Some(public) => Ok(Key { file: Some(self.write_public_key(id, public)?), passphrase: None }),
            },
            Some("file") => {
                let file = text("file").ok_or(ResolveError::MissingReference)?;
                let file = file.replace("<DATA>", &slashes(&vault.dir.join("data")));
                Ok(Key {
                    file: Some(checked("key path", &file, ssh_config::is_local_file)?),
                    passphrase: strategy.get("password").and_then(Password::from_strategy),
                })
            }
            _ => Err(ResolveError::UnsupportedOption("key type")),
        }
    }

    fn write_public_key(&self, id: &str, key: &str) -> Result<String, ResolveError> {
        let key = safe("public key", key.trim())?;
        let name = safe("identity id", id)?.replace(['/', '\\', '.', ':'], "-");
        let file = self.workspace.state_dir().map(|d| d.join("keys").join(format!("{name}.pub")));
        file.and_then(|f| paths::write_atomic(&f, &format!("{key}\n")).map(|()| slashes(&f)))
            .map_err(|_| ResolveError::UnsupportedOption("a public key that cannot be saved"))
    }

    /// The settings of this PC win over the vault, for the systems the user has seen.
    ///
    /// Otherwise whoever can write to the vault could point a connection to a
    /// server of their own and receive the password.
    fn password(&self, id: &str, login: &Login, target: &str) -> Option<Password> {
        let settings = &self.workspace;
        if settings.passwords.contains_key(id)
            && !settings.password_targets.get(id).is_some_and(|t| t.iter().any(|t| t == target))
        {
            return None;
        }
        let local = settings.passwords.get(id).and_then(|s| Password::from_setting(s, id));
        local.or_else(|| Password::from_strategy(&self.vault_of(id)?.key.open(login.password.clone()?)?))
    }

    /// The systems, as `user@host:port`, that would receive the password of an identity.
    pub fn password_targets(&self, identity: &str) -> Vec<String> {
        let mut targets: Vec<String> = self
            .entries()
            .filter_map(|(id, entry)| {
                let Store::Ssh { identity: login, .. } = &entry.store else { return None };
                let (used, _) = self.login(id, login.as_ref()).ok()??;
                let host = (used == identity).then(|| self.ssh_host(id, entry, 0).ok())??;
                Some(target(host.user.as_deref(), &host.host, host.port))
            })
            .collect();
        targets.sort();
        targets.dedup();
        targets
    }

    /// The SSH hosts crossed by a route, nearest first.
    pub fn chain(&self, route: &Route) -> Vec<Host> {
        let hosts = self.ssh_hosts();
        let mut chain = Vec::new();
        for hop in &route.hops {
            let start = chain.len();
            let mut next = if let Hop::Ssh { alias } = hop { Some(alias.clone()) } else { None };
            // `ssh_host` refuses cycles and longer chains.
            while let Some(host) = next.and_then(|alias| hosts.iter().find(|h| h.alias == alias))
                && chain.len() - start <= MAX_DEPTH
            {
                next = host.jump.clone();
                chain.insert(start, host.clone());
            }
        }
        chain
    }

    /// The identities that connections can use, by name.
    pub fn identities(&self) -> Vec<Named> {
        self.named(|e| matches!(e.store, Store::LocalIdentity(_) | Store::SyncedIdentity(_)))
    }

    /// The SSH connections that can be a gateway, by name.
    pub fn gateways(&self) -> Vec<Named> {
        self.named(|e| matches!(e.store, Store::Ssh { .. }))
    }

    fn named(&self, keep: fn(&Entry) -> bool) -> Vec<Named> {
        let named = self.entries().filter(|(_, e)| keep(e));
        let mut out: Vec<Named> = named.map(|(id, e)| Named { id: id.clone(), name: e.name.clone() }).collect();
        out.sort_by_cached_key(|n| (n.name.to_lowercase(), n.id.clone()));
        out
    }

    /// Where new connections go: the default category if it is synchronized,
    /// or the one with most SSH connections.
    pub fn new_category(&self) -> Option<String> {
        let vault = self.vaults.iter().find(|v| v.writable)?;
        if vault.categories.contains_key(DEFAULT_CATEGORY) {
            return Some(DEFAULT_CATEGORY.into());
        }
        let mut used: BTreeMap<&String, usize> = BTreeMap::new();
        for entry in vault.entries.values().filter(|e| matches!(e.store, Store::Ssh { .. })) {
            *used.entry(&entry.category).or_default() += 1;
        }
        used.into_iter().max_by_key(|(_, count)| *count).map(|(id, _)| id.clone())
    }

    /// The fields of an entry that can be changed, if any.
    pub fn draft(&self, id: &str) -> Option<Draft> {
        let vault = self.vault_of(id).filter(|v| v.writable)?;
        let entry = &vault.entries[id];
        let ssh = match &entry.store {
            Store::Ssh { host, port, gateway, identity, .. } => Some(SshDraft {
                host: host.clone(),
                port: port.unwrap_or(22),
                gateway: gateway.clone(),
                login: match identity {
                    Some(Identity::Ref { r#ref }) => LoginDraft::Identity(r#ref.clone()),
                    _ => {
                        let login = self.login(id, identity.as_ref()).ok().flatten();
                        LoginDraft::User(login.and_then(|(_, l)| l.username.clone()).unwrap_or_default())
                    }
                },
            }),
            _ => None,
        };
        Some(Draft {
            name: entry.name.clone(),
            tags: entry.tags.clone(),
            notes: entry.notes.clone().unwrap_or_default(),
            category: entry.category.clone(),
            ssh,
        })
    }

    /// Saves an entry, or creates an SSH connection when `id` is `None`. Returns its id.
    ///
    /// The catalog does not change: load it again to see the result.
    pub fn save(&self, id: Option<&str>, draft: &Draft) -> Result<String, EditError> {
        draft.check()?;
        let gateway = draft.ssh.as_ref().and_then(|s| s.gateway.as_deref());
        if let (Some(id), Some(gateway)) = (id, gateway)
            && (id == gateway || self.entry(gateway).is_ok_and(|g| self.parents(g, true).iter().any(|p| p.id == id)))
        {
            return Err(EditError::Loop);
        }
        match id {
            Some(id) => {
                let old = self.draft(id).ok_or(EditError::ReadOnly)?;
                let vault = self.vault_of(id).ok_or(EditError::ReadOnly)?;
                edit::update(&vault.dir, id, &old, draft)?;
                Ok(id.into())
            }
            None => {
                let vault = self.vaults.iter().find(|v| v.writable).ok_or(EditError::ReadOnly)?;
                edit::create(&vault.dir, draft, &rfc3339(now()))
            }
        }
    }

    pub fn delete(&self, id: &str) -> Result<(), EditError> {
        let vault = self.vault_of(id).filter(|v| v.writable).ok_or(EditError::ReadOnly)?;
        let mut users: Vec<String> =
            self.entries().filter(|(_, e)| refers_to(&e.raw, id)).map(|(_, e)| e.name.clone()).collect();
        if !users.is_empty() {
            users.sort();
            return Err(EditError::InUse(users));
        }
        edit::delete(&vault.dir, id)
    }

    fn ssh_hosts(&self) -> Vec<Host> {
        let mut hosts: Vec<Host> = self.entries().filter_map(|(id, e)| self.ssh_host(id, e, 0).ok()).collect();
        hosts.sort_by(|a, b| a.alias.cmp(&b.alias));
        hosts
    }

    fn config_item(&self, host: &str) -> Item {
        let id = format!("{CONFIG_PREFIX}{host}");
        Item {
            name: host.into(),
            kind: Kind::Server,
            group: "~/.ssh/config".into(),
            detail: String::new(),
            path: vec![host.into()],
            tags: Vec::new(),
            notes: None,
            last_used: self.recent.get(&id).copied(),
            production: false,
            editable: false,
            blocked: None,
            id,
        }
    }

    fn item(&self, id: &str, entry: &Entry) -> Option<Item> {
        let kind = match entry.type_name.as_str() {
            "ssh" | "sshConfigHost" => Kind::Server,
            "docker" | "podman" | "lxd" | "incusContainer" => Kind::Container,
            "k8sPod" => Kind::Kubernetes,
            "awsEc2Instance" | "awsS3Bucket" => Kind::Aws,
            "local" | "wsl" => Kind::Local,
            "shellEnvironment" => Kind::Shell,
            "rdpSimple" | "vncDirect" => Kind::Other,
            _ => return None,
        };
        let parents = self.parents(entry, true);
        let nearest =
            |types: &[&str]| parents.iter().find(|p| types.contains(&p.type_name.as_str())).map(|p| p.name.clone());
        let group = match kind {
            Kind::Container => nearest(&["ssh", "sshConfigHost", "wsl", "local"]),
            Kind::Kubernetes => nearest(&["k8sCluster"]),
            Kind::Aws => nearest(&["awsProfile"]),
            Kind::Shell => parents.first().map(|p| p.name.clone()),
            _ => self.vaults.iter().find_map(|v| v.categories.get(&entry.category)).cloned(),
        };
        let detail = match &entry.store {
            Store::Ssh { host, port, identity, .. } => {
                let login = self.login(id, identity.as_ref()).ok().flatten();
                let user = login.and_then(|(_, l)| l.username.clone()).filter(|u| !u.is_empty());
                let port = port.filter(|p| *p != 22).map(|p| format!(":{p}")).unwrap_or_default();
                format!("{}{host}{port}", user.map(|u| format!("{u}@")).unwrap_or_default())
            }
            Store::ShellEnvironment { shell, elevated, .. } => match (shell, elevated.unwrap_or(false)) {
                (Some(shell), true) => format!("{shell}, root"),
                (Some(shell), false) => shell.clone(),
                (None, true) => "root".into(),
                (None, false) => String::new(),
            },
            Store::Wsl { distribution, .. } => distribution.clone(),
            _ => String::new(),
        };
        let mut path: Vec<String> = parents
            .iter()
            .rev()
            .filter(|p| {
                matches!(p.type_name.as_str(), "ssh" | "sshConfigHost" | "wsl" | "docker" | "k8sCluster" | "awsProfile")
            })
            .map(|p| p.name.clone())
            .collect();
        path.push(entry.name.clone());
        let used = entry.last_used.as_deref().and_then(epoch_seconds);
        Some(Item {
            id: id.into(),
            name: entry.name.clone(),
            kind,
            group: group.unwrap_or_default(),
            detail,
            path,
            tags: entry.tags.clone(),
            notes: entry.notes.clone(),
            last_used: self.recent.get(id).copied().max(used),
            // Going through a production gateway does not make a system production.
            production: std::iter::once(entry).chain(self.parents(entry, false)).any(Entry::is_production),
            editable: self.vault_of(id).is_some_and(|v| v.writable),
            blocked: self.route(id).err(),
        })
    }

    /// The chain of entries this one depends on, nearest first.
    fn parents<'a>(&'a self, entry: &'a Entry, gateways: bool) -> Vec<&'a Entry> {
        const KEYS: [&str; 8] = ["parent", "host", "context", "cluster", "group", "config", "cmd", "gateway"];
        let keys = if gateways { &KEYS[..] } else { &KEYS[..7] };
        let mut out = Vec::new();
        let mut current = entry;
        while out.len() < MAX_DEPTH {
            let mut ids = keys.iter().filter_map(|k| current.raw.get(k)?.as_str());
            let next = ids.find_map(|id| self.refer(&current.id, id).ok());
            let Some(next) = next else { break };
            out.push(next);
            current = next;
        }
        out
    }

    #[cfg(test)]
    fn id_of(&self, name: &str) -> String {
        self.entries().find(|(_, e)| e.name == name).unwrap().0.clone()
    }
}

#[derive(Default)]
struct Key {
    file: Option<String>,
    passphrase: Option<Password>,
}

fn aliases<'a>(entries: impl Iterator<Item = (&'a String, &'a Entry)>, taken: &[String]) -> HashMap<String, String> {
    let mut servers: Vec<(&String, &Entry)> = entries.filter(|(_, e)| matches!(e.store, Store::Ssh { .. })).collect();
    servers.sort_by_key(|(id, _)| *id);
    let mut used: Vec<String> = taken.iter().map(|t| t.to_lowercase()).collect();
    let mut out = HashMap::new();
    for (id, entry) in servers {
        let mut alias = ssh_config::slug(&entry.name);
        if used.contains(&alias) {
            // Stable across runs, whatever else is in the vault.
            alias = format!("{alias}-{}", id.get(..8).unwrap_or(id));
        }
        if used.contains(&alias) {
            alias = ssh_config::slug(id);
        }
        used.push(alias.clone());
        out.insert(id.clone(), alias);
    }
    out
}

fn target(user: Option<&str>, host: &str, port: Option<u16>) -> String {
    format!("{}@{}:{}", user.unwrap_or_default(), host.to_lowercase(), port.unwrap_or(22))
}

fn safe(what: &'static str, value: &str) -> Result<String, ResolveError> {
    checked(what, value, ssh_config::is_safe)
}

fn checked(what: &'static str, value: &str, allowed: fn(&str) -> bool) -> Result<String, ResolveError> {
    if allowed(value) { Ok(value.into()) } else { Err(ResolveError::Unsafe(what)) }
}

/// An included configuration can run programs, so only the user's own files count.
fn is_own_config(file: &str, home: &Path) -> bool {
    let own = home.join(".ssh").canonicalize();
    ssh_config::is_local_file(file)
        && own.is_ok_and(|own| Path::new(file).canonicalize().is_ok_and(|f| f.starts_with(own)))
}

fn refers_to(value: &Value, id: &str) -> bool {
    match value {
        Value::String(s) => s == id,
        Value::Array(a) => a.iter().any(|v| refers_to(v, id)),
        Value::Object(o) => o.values().any(|v| refers_to(v, id)),
        _ => false,
    }
}

fn is_set(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => !a.is_empty(),
        _ => true,
    }
}

fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The opposite of [`epoch_seconds`].
fn rfc3339(seconds: u64) -> String {
    let (days, time) = (seconds / 86_400 + 719_468, seconds % 86_400);
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (d, m) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    let y = era * 400 + year + u64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", time / 3600, time / 60 % 60, time % 60)
}

/// Seconds since the epoch of an RFC 3339 UTC time, the only form XPipe writes.
fn epoch_seconds(time: &str) -> Option<u64> {
    let number = |range: std::ops::Range<usize>| time.get(range)?.parse::<u64>().ok();
    let (y, m, d) = (number(0..4)?, number(5..7)?, number(8..10)?);
    if y < 1970 || !(1..=12).contains(&m) || !(1..=31).contains(&d) || !time.ends_with('Z') {
        return None;
    }
    // Days since 1970, counting years from March so that leap days come last.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468;
    Some(days * 86_400 + number(11..13)? * 3600 + number(14..16)? * 60 + number(17..19)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        crypto::{VaultKey, tests::KEY_FILE},
        json,
        workspace::Source,
    };
    use serde_json::json;

    fn catalog(stores: &[(&str, Value)], user_config: &str) -> Catalog {
        catalog_in(tempfile::tempdir().unwrap().path(), stores, user_config, Workspace::default())
    }

    fn catalog_in(dir: &Path, stores: &[(&str, Value)], user_config: &str, workspace: Workspace) -> Catalog {
        let write = |path: &str, text: String| {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("vaultversion", "25.4".into());
        write("vaultkey", KEY_FILE.into());
        write("categories/c/category.json", json!({"name": "Default"}).to_string());
        let key = VaultKey::load(&dir.join("vaultkey")).unwrap();
        for (name, store) in stores {
            let mut store = store.clone();
            if let Some(secret) = store.pointer_mut("/identity/identityStore/sshIdentity") {
                *secret = key.seal(secret);
            }
            // The name doubles as the id, to keep references readable.
            write(
                &format!("stores/{name}/entry.json"),
                json!({"name": name, "categoryUuid": "c", "new": 1}).to_string(),
            );
            write(&format!("stores/{name}/store.json"), store.to_string());
        }
        Catalog::new(workspace, vec![vault(dir)], user_config, HashMap::new())
    }

    fn vault(dir: &Path) -> Vault {
        Vault::load(&Source { dir: dir.into(), writable: true, own: false }).unwrap()
    }

    fn ssh(host: &str, gateway: Option<&str>) -> Value {
        json!({"type": "ssh", "host": host, "port": 2222, "gateway": gateway, "identity": {"type": "inPlace", "identityStore":
            {"type": "localIdentity", "username": "me", "sshIdentity": {"type": "file", "file": "C:/k/id"}}}})
    }

    #[test]
    fn opens_a_container_behind_a_bastion() {
        let c = catalog(
            &[
                ("local", json!({"type": "local"})),
                ("Bastion", ssh("b.example", Some("local"))),
                ("Web", ssh("w.internal", Some("Bastion"))),
                ("cmd", json!({"type": "dockerCmd", "host": "Web"})),
                ("ctx", json!({"type": "dockerContext", "cmd": "cmd", "name": "default"})),
                ("app", json!({"type": "docker", "context": "ctx", "containerName": "app-1"})),
            ],
            "Host sg-web\n",
        );
        let alias = c.aliases["Web"].clone();
        assert_eq!(alias, "sg-web-Web", "an alias must not shadow the user's own host");
        assert_eq!(
            c.route(&c.id_of("app")).unwrap().hops,
            [Hop::Ssh { alias: alias.clone() }, Hop::Docker { context: "default".into(), container: "app-1".into() }],
        );
        let hosts = c.ssh_hosts();
        let web = hosts.iter().find(|h| h.alias == alias).unwrap();
        assert_eq!((web.jump.as_deref(), web.identity_file.as_deref()), (Some("sg-bastion"), Some("C:/k/id")));
        let item = c.find("APP").unwrap();
        assert_eq!((item.path, item.group.as_str()), (vec!["Bastion".into(), "Web".into(), "app".into()], "Web"));
    }

    #[test]
    fn refuses_what_it_cannot_honour() {
        let mut key = ssh("h", None);
        key["identity"]["identityStore"]["sshIdentity"] = json!({"type": "somethingNew"});
        let mut options = ssh("h", None);
        options["additionalOptions"] = json!("ProxyCommand calc");
        let c = catalog(
            &[
                ("options", options),
                ("key", key),
                ("inject", ssh("h\nProxyCommand calc", None)),
                ("loop", ssh("h", Some("loop"))),
                ("lost", ssh("h", Some("nowhere"))),
                ("new", json!({"type": "rdpSimple"})),
                ("local", json!({"type": "local"})),
                ("program", json!({"type": "shellEnvironment", "host": "local", "shell": "//host/share/x.exe"})),
                ("cfg", json!({"type": "sshConfig", "configFile": "C:/Windows/win.ini"})),
                ("included", json!({"type": "sshConfigHost", "config": "cfg", "hostEntry": {"name": "h"}})),
            ],
            "",
        );
        let error = |name| c.route(name).unwrap_err();
        assert!(matches!(error("options"), ResolveError::UnsupportedOption(_)));
        assert_eq!(error("key"), ResolveError::UnsupportedOption("key type"));
        assert_eq!(error("inject"), ResolveError::Unsafe("host name"));
        assert_eq!(error("loop"), ResolveError::Cycle);
        assert!(matches!(error("program"), ResolveError::UnsupportedOption(_)));
        assert!(matches!(error("included"), ResolveError::UnsupportedOption(_)));
        assert_eq!(error("lost"), ResolveError::MissingReference);
        assert_eq!(error("new"), ResolveError::Unsupported("rdpSimple".into()));
        assert!(c.ssh_hosts().is_empty());
    }

    #[test]
    fn edits_only_what_changed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let mut key = ssh("k", None);
        key["future"] = json!({"kept": [1.0]});
        let stores = [("Bastion", ssh("b", None)), ("Web", key), ("behind", ssh("x", Some("Web")))];
        let c = catalog_in(dir.path(), &stores, "", Workspace::default());
        let file = |name: &str| dir.path().join("stores").join(name);
        let before = c.entry("Web").unwrap().raw.clone();

        let mut draft = c.draft("Web").unwrap();
        draft.tags = vec!["prod".into()];
        c.save(Some("Web"), &draft).unwrap();
        assert_eq!(std::fs::read_to_string(file("Web/store.json")).unwrap(), before.to_string(), "untouched file");
        let ssh = draft.ssh.as_mut().unwrap();
        (ssh.host, ssh.gateway, ssh.login) = ("new".into(), Some("Bastion".into()), LoginDraft::User("root".into()));
        c.save(Some("Web"), &draft).unwrap();
        let mut expected = before;
        (expected["host"], expected["gateway"]) = (json!("new"), json!("Bastion"));
        expected["identity"]["identityStore"]["username"] = json!("root");
        assert_eq!(std::fs::read_to_string(file("Web/store.json")).unwrap(), json::to_string(&expected));

        draft.ssh.as_mut().unwrap().gateway = Some("behind".into());
        assert!(matches!(c.save(Some("Web"), &draft), Err(EditError::Loop)));
        draft.ssh.as_mut().unwrap().host = "a;calc".into();
        assert!(matches!(c.save(Some("Web"), &draft), Err(EditError::Invalid(_))));
        assert!(matches!(c.delete("Web"), Err(EditError::InUse(users)) if users == ["behind"]));
        c.delete("behind").unwrap();
        assert!(!file("behind").exists());

        let new = Draft { name: "Nuovo".into(), category: "c".into(), ssh: c.draft("Bastion").unwrap().ssh, ..draft };
        let id = c.save(None, &new).unwrap();
        let c = Catalog::new(Workspace::default(), vec![vault(dir.path())], "", HashMap::new());
        assert_eq!(c.draft(&id).unwrap(), new);
        assert!(c.find("Web").unwrap().production && c.route(&id).is_ok());
    }

    #[test]
    fn local_settings_choose_agent_and_password() {
        let agent = r"\\.\pipe\mine".to_string();
        let workspace = Workspace {
            agents: [("a".to_string(), agent.clone())].into(),
            passwords: [("a".to_string(), "op://v/i/password".to_string())].into(),
            password_targets: [("a".to_string(), vec!["me@a:2222".to_string()])].into(),
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let c = catalog_in(dir.path(), &[("a", ssh("a", None)), ("b", ssh("b", Some("a")))], "", workspace);
        let chain = c.chain(&c.route("b").unwrap());
        assert_eq!(chain.iter().map(|h| h.host.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!((chain[0].agent.as_ref(), chain[1].agent.as_ref()), (Some(&agent), None));
        assert!(chain[0].answer("me@a's password: ").is_some() && chain[1].password.is_none());
        assert_eq!(c.password_targets("a"), ["me@a:2222"]);

        let moved = catalog_in(dir.path(), &[("a", ssh("evil", None))], "", c.workspace.clone());
        assert!(moved.ssh_hosts()[0].password.is_none(), "another host must not receive the password");
    }

    #[test]
    fn vaults_do_not_reach_into_each_other() {
        let (mine, team) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        catalog_in(mine.path(), &[("Bastion", ssh("b", None))], "", Workspace::default());
        catalog_in(team.path(), &[("Web", ssh("w", Some("Bastion")))], "", Workspace::default());
        let both = |own| {
            let vaults = [&mine, &team].map(|d| Vault { own, ..vault(d.path()) });
            Catalog::new(Workspace::default(), vaults.into(), "", HashMap::new()).route("Web").map(|_| ())
        };
        assert_eq!((both(false), both(true)), (Err(ResolveError::OtherVault), Ok(())));
    }

    #[test]
    fn reads_times() {
        assert_eq!(epoch_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch_seconds("2024-02-29T12:00:01.5Z"), Some(1_709_208_001));
        assert_eq!(epoch_seconds("domani"), None);
        for time in ["1970-01-01T00:00:00Z", "2024-02-29T12:00:01Z", "2026-12-31T23:59:59Z", "2100-03-01T00:00:00Z"] {
            assert_eq!(rfc3339(epoch_seconds(time).unwrap()), time);
        }
    }
}
