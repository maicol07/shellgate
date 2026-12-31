use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use jiff::Timestamp;
use serde::Serialize;
use serde_json::Value;

use crate::{
    domains,
    edit::{self, Draft, EditError, LoginDraft, SshDraft},
    hop::{Cluster, Hop, Profile, Route},
    live::{Container, Instance, Service, Snapshot, Task},
    operate::Action,
    password::Password,
    paths::{self, PathsError},
    repo::{self, Repository},
    ssh_config::{self, Host},
    store::{Identity, Login, Store},
    sync,
    team::{self, Mapped},
    tree::{Role, Spot},
    vault::{Category, Entry, Vault, VaultError},
    workspace::Workspace,
};

pub(crate) const MAX_DEPTH: usize = 16;
const LOCAL_SHELLS: &[&str] = if cfg!(windows) { &["powershell", "pwsh", "cmd"] } else { &crate::script::UNIX };
/// The category "Default" of every XPipe vault.
pub(crate) const DEFAULT_CATEGORY: &str = "97458c07-75c0-4f9d-a06e-92d8cdf67c40";
/// Prefix of the ids of hosts that exist only in `~/.ssh/config`.
const CONFIG_PREFIX: &str = "ssh-config:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Server,
    /// Containers, and the tasks of a Swarm.
    Container,
    /// Compose projects, and the services of a Swarm.
    Service,
    Kubernetes,
    Aws,
    Local,
    Shell,
    Other,
}

/// What the source of a connection said about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct State {
    pub running: bool,
    pub text: String,
}

/// Something that a source lists. `source` is the id of the entry of the vault
/// for the AWS profile, the cluster or the Docker context.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    Instance {
        source: String,
        instance: String,
    },
    Pod {
        source: String,
        namespace: Option<String>,
        name: String,
    },
    Container {
        source: String,
        name: String,
    },
    Project {
        source: String,
        name: String,
    },
    Service {
        source: String,
        name: String,
    },
    Task {
        source: String,
        container: String,
        task: String,
    },
    /// An S3 bucket.
    Bucket {
        source: String,
        name: String,
    },
}

impl Place {
    pub fn source(&self) -> &str {
        match self {
            Self::Instance { source, .. }
            | Self::Pod { source, .. }
            | Self::Container { source, .. }
            | Self::Project { source, .. }
            | Self::Service { source, .. }
            | Self::Task { source, .. }
            | Self::Bucket { source, .. } => source,
        }
    }

    /// An id for what is not in the vault.
    pub(crate) fn id(&self) -> String {
        let source = self.source();
        match self {
            Self::Instance { instance, .. } => format!("{source}/instance/{instance}"),
            Self::Pod { namespace, name, .. } => {
                format!("{source}/pod/{}/{name}", namespace.as_deref().unwrap_or_default())
            }
            Self::Container { name, .. } => format!("{source}/container/{name}"),
            Self::Project { name, .. } => format!("{source}/project/{name}"),
            Self::Service { name, .. } => format!("{source}/service/{name}"),
            Self::Task { container, .. } => format!("{source}/task/{container}"),
            Self::Bucket { name, .. } => format!("{source}/bucket/{name}"),
        }
    }
}

/// How to question a source.
pub enum Origin {
    Aws(Profile),
    Kubernetes(Route, Cluster),
    Docker(Route, String),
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
    pub public_ip: Option<String>,
    /// The site that it serves, as far as Shellgate knows.
    pub site: Option<String>,
    /// The systems crossed to get there, this one included.
    pub path: Vec<String>,
    /// Where [`crate::tree`] puts it, from the category down.
    #[serde(skip)]
    pub place: Vec<Spot>,
    #[serde(skip)]
    pub role: Option<Role>,
    pub tags: Vec<String>,
    pub notes: Option<String>,
    /// Seconds since the Unix epoch.
    pub last_used: Option<u64>,
    /// Tagged as production, or running on a system that is.
    pub production: bool,
    /// Whether [`Catalog::draft`] and [`Catalog::delete`] work.
    pub editable: bool,
    /// As of the last refresh of `source`, if any.
    pub state: Option<State>,
    /// What to refresh to update the state.
    pub source: Option<String>,
    pub actions: Vec<Action>,
    pub logs: bool,
    /// Whether [`crate::Files`] can enter it.
    pub files: bool,
    /// Why the connection cannot be opened, if it cannot.
    pub blocked: Option<ResolveError>,
}

impl Item {
    /// What is worth knowing under its name, each thing once.
    pub fn summary(&self) -> String {
        let mut out = self.detail.clone();
        for part in [&self.public_ip, &self.site].into_iter().flatten().filter(|p| !self.detail.contains(*p)) {
            if !out.is_empty() {
                out.push_str(" · ");
            }
            out.push_str(part);
        }
        out
    }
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
    #[error("its address is not known yet: refresh its state")]
    NoAddress,
    #[error("it is not running")]
    Stopped,
    #[error("it runs on {0}, and no SSH connection leads there")]
    NoNode(String),
    #[error("it has no shell of its own")]
    NoShell,
    #[error("it is a bucket: it has files, but no shell")]
    OnlyFiles,
    #[error("the team asks for the identity \"{0}\": choose what it is on this PC")]
    Unmapped(String),
}

/// How a connection logs in.
struct Access<'a> {
    /// What the settings of this PC call it.
    id: &'a str,
    user: Option<&'a str>,
    /// The entry with the key, and the key.
    key: Option<(&'a str, &'a Value)>,
    password: Option<&'a Value>,
}

impl<'a> Access<'a> {
    fn new(id: &'a str, login: &'a Login) -> Self {
        Self {
            id,
            user: login.username.as_deref().filter(|u| !u.is_empty()),
            key: login.ssh_identity.as_ref().filter(|i| !i.is_null()).map(|i| (id, i)),
            password: login.password.as_ref(),
        }
    }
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
    /// The last answers, by source.
    live: HashMap<String, Snapshot>,
    /// What the sources list and the vault does not have, by id.
    discovered: BTreeMap<String, Place>,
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
            if !source.writable && vaults.iter().any(|v| v.team.is_none()) {
                // What XPipe synchronizes comes from the clones, deletions included.
                let synced = sync::tracked_entries(&source.dir);
                vault.keep(|id| !synced.contains(id));
            }
            vault.keep(|id| !vaults.iter().any(|v| v.entries.contains_key(id)));
            vaults.push(vault);
        }
        let dir = workspace.live_dir()?;
        let sources = vaults.iter().flat_map(|v| &v.entries).filter(|(_, e)| is_source(e));
        let live = sources
            .filter_map(|(id, _)| {
                let text = std::fs::read(dir.join(format!("{id}.json"))).ok()?;
                let mut snapshot: Snapshot = serde_json::from_slice(&text).ok()?;
                snapshot.domains = domains::load(&dir, id);
                Some((id.clone(), snapshot))
            })
            .collect();
        Ok(Self::new(workspace.clone(), vaults, &config, recent, live))
    }

    #[cfg(test)]
    pub(crate) fn empty() -> Self {
        Self::of(Workspace::default(), Vec::new())
    }

    #[cfg(test)]
    pub(crate) fn of(workspace: Workspace, vaults: Vec<Vault>) -> Self {
        Self::new(workspace, vaults, "", HashMap::new(), HashMap::new())
    }

    fn new(
        workspace: Workspace,
        mut vaults: Vec<Vault>,
        user_config: &str,
        recent: HashMap<String, u64>,
        live: HashMap<String, Snapshot>,
    ) -> Self {
        // Of two vaults that say to be the same team, only the first one gets the identities.
        let mut teams = HashSet::new();
        for team in vaults.iter_mut().filter_map(|v| v.team.as_mut()) {
            if !teams.insert(team.id) {
                team.identities.clear();
            }
        }
        let config_hosts = ssh_config::host_names(user_config);
        let mut catalog = Self {
            workspace,
            vaults,
            aliases: HashMap::new(),
            config_hosts,
            recent,
            live,
            discovered: BTreeMap::new(),
        };
        let known: HashSet<Place> = catalog.entries().filter_map(|(id, _)| catalog.place(id)).collect();
        let found = catalog.live.iter().flat_map(|(source, snapshot)| places(source, snapshot));
        // The vault may have the container of a task.
        let is_known = |p: &Place| match p {
            Place::Task { source, container, .. } => {
                known.contains(&Place::Container { source: source.clone(), name: container.clone() })
            }
            _ => known.contains(p),
        };
        let new = found.filter(|p| !is_known(p)).map(|p| (p.id(), p));
        // Ids end up in command lines, and the names come from other systems.
        catalog.discovered = new.filter(|(id, _)| is_plain_id(id)).collect();
        let mut servers: Vec<(&str, &str)> = catalog
            .entries()
            .filter(|(_, e)| matches!(e.store, Store::Ssh { .. } | Store::AwsEc2Instance { .. }))
            .map(|(id, e)| (id.as_str(), e.name.as_str()))
            .collect();
        servers.extend(catalog.discovered.iter().filter_map(|(id, place)| {
            let Place::Instance { instance, .. } = place else { return None };
            Some((id.as_str(), catalog.instance(place)?.name.as_deref().unwrap_or(instance)))
        }));
        catalog.aliases = aliases(servers, &catalog.config_hosts);
        catalog
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn unreadable(&self) -> usize {
        self.vaults.iter().map(|v| v.unreadable.len()).sum()
    }

    pub(crate) fn vaults(&self) -> impl Iterator<Item = &Vault> {
        self.vaults.iter()
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = (&String, &Entry)> {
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
            .chain(self.discovered.iter().filter_map(|(id, place)| self.discovered_item(id, place)))
            .collect();
        for item in &mut items {
            item.site = self.site(&item.id);
            item.public_ip = self.place(&item.id).and_then(|p| self.instance(&p)).and_then(|i| i.public_ip.clone());
        }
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
        // For a gateway `ssh` runs another `ssh -F` without quotes: on macOS the path cannot have the space of
        // "Application Support".
        let file = if cfg!(windows) {
            dir.join("ssh_config")
        } else {
            let workspace = dir.file_name().expect("the folder of a workspace has a name");
            paths::cache_dir()?.join("ssh").join(workspace).join("ssh_config")
        };
        paths::write_atomic(&file, &text)?;
        Ok(file)
    }

    /// Writes only the hosts, for an `Include` in the user's own configuration.
    pub fn export_hosts(&self) -> Result<std::path::PathBuf, PathsError> {
        self.write_hosts(&paths::data_dir()?)
    }

    fn write_hosts(&self, dir: &Path) -> Result<std::path::PathBuf, PathsError> {
        let file = dir.join("hosts.conf");
        let known = std::fs::read(paths::home()?.join(".ssh").join("known_hosts")).unwrap_or_default();
        let keys_file = dir.join("known_hosts");
        let (hosts, keys) = ssh_config::render(&self.ssh_hosts(), &String::from_utf8_lossy(&known), &keys_file);
        paths::write_atomic(&keys_file, &keys)?;
        paths::write_atomic(&file, &hosts)?;
        Ok(file)
    }

    // ponytail: two launches in the same instant can lose one timestamp, harmless here.
    pub fn mark_used(&mut self, id: &str) -> Result<(), PathsError> {
        self.recent.insert(id.into(), now());
        let sorted: BTreeMap<_, _> = self.recent.iter().collect();
        let text = serde_json::to_string(&sorted).expect("a map of numbers serializes");
        paths::write_atomic(&paths::data_dir()?.join("recent.json"), &text)
    }

    /// The entries that can be asked for what they contain, with the kind of what they list.
    pub fn sources(&self) -> Vec<(String, Kind)> {
        let kind = |entry: &Entry| match entry.store {
            Store::AwsProfile { .. } => Kind::Aws,
            Store::K8sCluster { .. } => Kind::Kubernetes,
            _ => Kind::Container,
        };
        let sources = self.entries().filter(|(id, e)| is_source(e) && self.origin(id).is_ok());
        let mut out: Vec<(String, Kind)> = sources.map(|(id, e)| (id.clone(), kind(e))).collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// When a source last answered, in seconds since the Unix epoch.
    pub fn refreshed(&self, source: &str) -> Option<u64> {
        self.live.get(source).map(|s| s.time)
    }

    pub fn name(&self, id: &str) -> String {
        if let Some(place) = self.discovered.get(id) {
            return self.place_name(place);
        }
        self.entry(id).map_or_else(|_| id.trim_start_matches(CONFIG_PREFIX).into(), |e| e.name.clone())
    }

    /// The connection behind a host of the generated SSH configuration.
    pub fn alias_name(&self, alias: &str) -> String {
        self.aliases.iter().find(|(_, a)| *a == alias).map_or_else(|| alias.into(), |(id, _)| self.name(id))
    }

    /// What a connection is for its source.
    pub fn place(&self, id: &str) -> Option<Place> {
        if let Some(place) = self.discovered.get(id) {
            return Some(place.clone());
        }
        match &self.entry(id).ok()?.store {
            Store::Docker { context, container_name, .. } => {
                self.refer(id, context).ok()?;
                Some(Place::Container { source: context.clone(), name: container_name.clone() })
            }
            Store::K8sPod { cluster, pod_name } => {
                let Store::K8sCluster { namespace_name, .. } = &self.refer(id, cluster).ok()?.store else {
                    return None;
                };
                let live = self.live.get(cluster).and_then(|s| s.pods.iter().find(|p| p.name == *pod_name));
                let namespace = live.map(|p| p.namespace.clone()).or(namespace_name.clone());
                Some(Place::Pod { source: cluster.clone(), namespace, name: pod_name.clone() })
            }
            Store::AwsEc2Instance { parent, instance_id, .. } => {
                let source = match &self.refer(id, parent).ok()?.store {
                    Store::AwsEc2Group { parent: profile } => {
                        self.refer(parent, profile).ok()?;
                        profile
                    }
                    _ => parent,
                };
                Some(Place::Instance { source: source.clone(), instance: instance_id.clone() })
            }
            Store::AwsS3Bucket { group, name } => {
                let Store::AwsS3Group { parent: profile } = &self.refer(id, group).ok()?.store else { return None };
                self.refer(group, profile).ok()?;
                Some(Place::Bucket { source: profile.clone(), name: name.clone() })
            }
            _ => None,
        }
    }

    pub fn origin(&self, source: &str) -> Result<Origin, ResolveError> {
        self.origin_at(source, 0)
    }

    fn origin_at(&self, source: &str, depth: usize) -> Result<Origin, ResolveError> {
        // Its shell does not matter: commands run without one.
        let host = |from: &str, host: &str| {
            self.refer(from, host)?;
            match self.resolve(host, depth + 1)? {
                Route { elevated: true, .. } => Err(ResolveError::UnsupportedOption("an elevated shell as a source")),
                route => Ok(Route { hops: route.hops, ..Default::default() }),
            }
        };
        match &self.entry(source)?.store {
            Store::DockerContext { cmd, name } => {
                let Store::DockerCmd { host: system } = &self.refer(source, cmd)?.store else {
                    return Err(ResolveError::MissingReference);
                };
                Ok(Origin::Docker(host(cmd, system)?, safe("Docker context", name)?))
            }
            Store::K8sCluster { cmd, context_name, namespace_name, config_file } => {
                let route = match cmd {
                    None => Route::default(),
                    Some(cmd) => match &self.refer(source, cmd)?.store {
                        Store::K8sCmd { host: system } => host(cmd, system)?,
                        _ => return Err(ResolveError::MissingReference),
                    },
                };
                let config = match config_file.as_deref() {
                    // XPipe may keep the path of another system: here `kubectl` has its own.
                    Some(file) if route.hops.is_empty() && file.starts_with('/') => None,
                    // These files can name programs to run.
                    Some(file) if route.hops.is_empty() => {
                        let own = paths::home().is_ok_and(|home| is_inside(file, &home.join(".kube")));
                        let error = ResolveError::UnsupportedOption("a Kubernetes configuration outside ~/.kube");
                        Some(own.then(|| file.to_string()).ok_or(error)?)
                    }
                    Some(file) if is_remote_kube_config(file) => Some(safe("configuration path", file)?),
                    Some(_) => {
                        return Err(ResolveError::UnsupportedOption("a Kubernetes configuration outside ~/.kube"));
                    }
                    None => None,
                };
                let namespace = namespace_name.as_deref().map(|n| safe("namespace", n)).transpose()?;
                Ok(Origin::Kubernetes(
                    route,
                    Cluster { config, context: safe("Kubernetes context", context_name)?, namespace },
                ))
            }
            Store::AwsProfile { source_from_file: Some(false), .. } => {
                Err(ResolveError::UnsupportedOption("AWS keys saved in the vault"))
            }
            Store::AwsProfile { name, region, .. } => Ok(Origin::Aws(Profile {
                name: safe("AWS profile", name)?,
                region: region.as_deref().map(|r| safe("AWS region", r)).transpose()?,
            })),
            _ => Err(ResolveError::MissingReference),
        }
    }

    pub(crate) fn snapshot(&self, source: &str) -> Option<&Snapshot> {
        self.live.get(source)
    }

    pub(crate) fn snapshots(&self) -> impl Iterator<Item = &Snapshot> {
        self.live.values()
    }

    pub(crate) fn instance(&self, place: &Place) -> Option<&Instance> {
        let Place::Instance { source, instance } = place else { return None };
        self.live.get(source)?.instances.iter().find(|i| i.id == *instance)
    }

    pub(crate) fn container(&self, place: &Place) -> Option<&Container> {
        let Place::Container { source, name } = place else { return None };
        self.live.get(source)?.containers.iter().find(|c| c.name == *name)
    }

    pub(crate) fn service(&self, place: &Place) -> Option<&Service> {
        let Place::Service { source, name } = place else { return None };
        self.live.get(source)?.services.iter().find(|s| s.name == *name)
    }

    /// Docker of a container, or of a task of a service, with its context and the name of the container.
    pub(crate) fn container_hop(&self, id: &str) -> Option<(Route, String, String)> {
        let id = match self.place(id) {
            Some(Place::Project { source, name }) => {
                let container = self.live.get(&source)?.containers.iter().find(|c| c.project == name)?;
                Place::Container { source, name: container.name.clone() }.id()
            }
            _ => id.into(),
        };
        let mut route = self.route(&id).ok()?;
        let Some(Hop::Docker { context, container }) = route.hops.pop() else { return None };
        Some((Route { hops: route.hops, ..Default::default() }, context, container))
    }

    /// The vault that keeps the link of a connection. What only this PC knows goes in the vault of the user.
    pub(crate) fn link_vault(&self, id: &str) -> Option<&Vault> {
        let owner = self.place(id).map_or_else(|| id.into(), |p| p.source().to_string());
        let own = || self.vaults.iter().find(|v| v.writable && v.own);
        match self.vault_of(id).or_else(|| self.vault_of(&owner)) {
            Some(vault) if vault.own && !vault.writable => own().or(Some(vault)),
            Some(vault) => Some(vault),
            None => own(),
        }
    }

    /// The repository of a connection, and the name of the Compose project or
    /// of the service that has the link in its place.
    pub fn repository(&self, id: &str) -> Option<(&Repository, Option<String>)> {
        let linked = |id: &str| self.link_vault(id)?.repositories.get(id);
        if let Some(repository) = linked(id) {
            return Some((repository, None));
        }
        let owner = self.owner(id)?;
        Some((linked(&owner.id())?, Some(self.place_name(&owner))))
    }

    /// The Compose project of a container, or the service of a task.
    pub(crate) fn owner(&self, id: &str) -> Option<Place> {
        let place = self.place(id)?;
        Some(match &place {
            Place::Container { source, name } if let Some(service) = swarm_service(name) => {
                Place::Service { source: source.clone(), name: service.into() }
            }
            Place::Container { source, .. } => {
                let project = &self.container(&place)?.project;
                Place::Project { source: source.clone(), name: project.clone() }
            }
            Place::Task { source, .. } => {
                let (task, live) = (self.task(&place)?, self.live.get(source)?);
                let service = live.services.iter().find(|s| s.owns(task))?;
                Place::Service { source: source.clone(), name: service.name.clone() }
            }
            _ => return None,
        })
    }

    /// Links a connection to a repository on every device, or removes the link.
    pub fn link(&self, id: &str, repository: Option<&Repository>) -> Result<(), EditError> {
        let vault = self.link_vault(id).filter(|v| v.writable).ok_or(EditError::ReadOnly)?;
        edit::update_extra(&vault.dir, repo::LINKS, |links| match repository {
            Some(repository) => drop(links.insert(id.into(), repo::link_value(repository))),
            None => drop(links.remove(id)),
        })
    }

    /// Whether [`Catalog::link`] works.
    pub fn is_linkable(&self, id: &str) -> bool {
        self.link_vault(id).is_some_and(|v| v.writable)
    }

    fn task(&self, place: &Place) -> Option<&Task> {
        let Place::Task { source, task, .. } = place else { return None };
        self.live.get(source)?.tasks.iter().find(|t| t.id == *task)
    }

    fn place_name(&self, place: &Place) -> String {
        match place {
            Place::Instance { instance, .. } => {
                self.instance(place).and_then(|i| i.name.clone()).unwrap_or_else(|| instance.clone())
            }
            Place::Pod { name, .. }
            | Place::Container { name, .. }
            | Place::Project { name, .. }
            | Place::Service { name, .. }
            | Place::Bucket { name, .. } => name.clone(),
            Place::Task { container, .. } => self.task(place).map_or_else(|| container.clone(), |t| t.name.clone()),
        }
    }

    /// The route to what a source lists. Instances with SSH are resolved by `id`.
    fn enter(&self, id: &str, place: &Place, depth: usize) -> Result<Route, ResolveError> {
        let live = self.live.get(place.source());
        let docker = |mut route: Route, context: String, container: &str| {
            route.hops.push(Hop::Docker { context, container: safe("container name", container)? });
            Ok(route)
        };
        match (self.origin_at(place.source(), depth)?, place) {
            (Origin::Docker(route, context), Place::Container { name, .. }) => docker(route, context, name),
            (Origin::Docker(..), Place::Task { container, .. }) => {
                let node = &self.task(place).ok_or(ResolveError::Stopped)?.node;
                // Here the context is the one of the node, not the one of the manager.
                let (route, context) = self.node(place.source(), node, depth)?;
                docker(route, context, container)
            }
            (Origin::Docker(..), Place::Service { source, .. }) => {
                let (service, tasks) = (self.service(place).ok_or(ResolveError::Stopped)?, live.map(|l| &l.tasks));
                let mut result = Err(ResolveError::Stopped);
                for task in tasks.into_iter().flatten().filter(|t| t.is_running() && service.owns(t)) {
                    result = self.enter(id, &task_place(source, task), depth);
                    if result.is_ok() {
                        break;
                    }
                }
                result
            }
            (Origin::Kubernetes(mut route, mut cluster), Place::Pod { namespace, name, .. }) => {
                if let Some(namespace) = namespace {
                    cluster.namespace = Some(safe("namespace", namespace)?);
                }
                route.hops.push(Hop::Kube { cluster, pod: safe("pod name", name)? });
                Ok(route)
            }
            (Origin::Aws(profile), Place::Instance { instance, .. }) => {
                if self.instance(place).is_some_and(|i| !i.is_running()) {
                    return Err(ResolveError::Stopped);
                }
                let uses_ssm =
                    self.entry(id).is_ok_and(|e| matches!(e.store, Store::AwsEc2Instance { use_ssm: Some(true), .. }));
                let hop = if uses_ssm {
                    let is_id = |i: &str| i.starts_with("i-") && i[2..].chars().all(|c| c.is_ascii_alphanumeric());
                    Hop::Ssm { profile, instance: checked("instance id", instance, is_id)? }
                } else {
                    let host = self.ssh_host(id, depth)?;
                    let hops = vec![Hop::Ssh { alias: host.alias }];
                    return Ok(Route { hops, server: Some(host.target), ..Default::default() });
                };
                Ok(Route { hops: vec![hop], ..Default::default() })
            }
            (_, Place::Project { .. }) => Err(ResolveError::NoShell),
            (_, Place::Bucket { .. }) => Err(ResolveError::OnlyFiles),
            _ => Err(ResolveError::MissingReference),
        }
    }

    /// How to use Docker on a node of the Swarm seen from `source`.
    fn node(&self, source: &str, hostname: &str, depth: usize) -> Result<(Route, String), ResolveError> {
        let error = || ResolveError::NoNode(hostname.into());
        let nodes = &self.live.get(source).ok_or_else(error)?.nodes;
        let node = nodes.iter().find(|n| n.hostname == hostname).ok_or_else(error)?;
        if node.this
            && let Origin::Docker(route, context) = self.origin_at(source, depth)?
        {
            return Ok((route, context));
        }
        let mut servers: Vec<(&String, Vec<&str>, String)> = self
            .aliases
            .keys()
            .filter(|id| self.refer(source, id.split('/').next().unwrap_or(id)).is_ok())
            .map(|id| (id, self.addresses(id), self.name(id)))
            .collect();
        servers.sort();
        // The address says more than the name, which may be the same in two networks.
        let same = |name: &str| name.split('.').next().unwrap_or(name).eq_ignore_ascii_case(hostname);
        let by_address = servers.iter().find(|(_, addresses, _)| addresses.contains(&node.address.as_str()));
        let found = by_address
            .or_else(|| servers.iter().find(|(_, addresses, name)| same(name) || addresses.iter().any(|a| same(a))));
        let route = match found {
            Some((id, ..)) => self.resolve(id, depth + 1)?,
            None => {
                let host = self.config_hosts.iter().find(|h| h.eq_ignore_ascii_case(hostname)).ok_or_else(error)?;
                Route { hops: vec![Hop::Ssh { alias: host.clone() }], ..Default::default() }
            }
        };
        Ok((route, "default".into()))
    }

    /// The addresses of a server, as other systems may know it.
    fn addresses(&self, id: &str) -> Vec<&str> {
        if let Ok(Entry { store: Store::Ssh { host, .. }, .. }) = self.entry(id) {
            return vec![host];
        }
        let instance = self.place(id).and_then(|p| self.instance(&p));
        instance.map(|i| i.addresses().map(String::as_str).collect()).unwrap_or_default()
    }

    pub(crate) fn vault_of(&self, id: &str) -> Option<&Vault> {
        self.vaults.iter().find(|v| v.entries.contains_key(id))
    }

    pub(crate) fn entry(&self, id: &str) -> Result<&Entry, ResolveError> {
        self.vaults.iter().find_map(|v| v.entries.get(id)).ok_or(ResolveError::MissingReference)
    }

    /// The entry `id`, as seen by the entry `from`.
    ///
    /// Whoever writes to a shared vault must not reach the connections and the
    /// identities of another one.
    pub(crate) fn refer(&self, from: &str, id: &str) -> Result<&Entry, ResolveError> {
        match (self.vault_of(from), self.vault_of(id)) {
            (Some(a), Some(b)) if reaches(a, b) => self.entry(id),
            (_, None) => Err(ResolveError::MissingReference),
            _ => Err(ResolveError::OtherVault),
        }
    }

    fn resolve(&self, id: &str, depth: usize) -> Result<Route, ResolveError> {
        if depth > MAX_DEPTH {
            return Err(ResolveError::Cycle);
        }
        if let Some(place) = self.discovered.get(id) {
            return self.enter(id, place, depth);
        }
        let entry = self.entry(id)?;
        let parent = |parent: &String| self.refer(id, parent).and_then(|_| self.resolve(parent, depth + 1));
        match &entry.store {
            Store::Local => Ok(Route::default()),
            Store::Ssh { .. } => {
                let host = self.ssh_host(id, depth)?;
                let hops = vec![Hop::Ssh { alias: host.alias }];
                Ok(Route { hops, server: Some(host.target), ..Default::default() })
            }
            Store::SshConfigHost { config, host_entry } => {
                if let Store::SshConfig { config_file: Some(file) } = &self.refer(id, config)?.store
                    && !paths::home().is_ok_and(|home| is_own_config(file, &home))
                {
                    return Err(ResolveError::UnsupportedOption("an SSH configuration outside ~/.ssh"));
                }
                let alias = checked("host name", &host_entry.name, ssh_config::is_host)?;
                // It would be that connection, whose address the vault can change after the user has approved the name.
                if self.aliases.values().any(|a| a.eq_ignore_ascii_case(&alias)) {
                    return Err(ResolveError::UnsupportedOption("the name of another connection"));
                }
                Ok(Route { server: Some(alias.clone()), hops: vec![Hop::Ssh { alias }], ..Default::default() })
            }
            Store::Docker { .. } | Store::K8sPod { .. } | Store::AwsEc2Instance { .. } | Store::AwsS3Bucket { .. } => {
                let place = self.place(id).ok_or(ResolveError::MissingReference)?;
                self.enter(id, &place, depth)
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
                let user = self.login(id, identity.as_ref())?.and_then(|l| l.user);
                let user = user.map(|u| checked("user name", u, ssh_config::is_user)).transpose()?;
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
                    return Err(ResolveError::UnsupportedOption(if cfg!(windows) {
                        "elevation on Windows"
                    } else {
                        "elevation on this Mac"
                    }));
                }
                if let Some(shell) = shell {
                    // On this PC the shell is a local program, and the vault may come from someone else.
                    if route.hops.is_empty() && !LOCAL_SHELLS.contains(&shell.as_str()) {
                        return Err(ResolveError::UnsupportedOption(if cfg!(windows) {
                            "a local shell other than cmd and PowerShell"
                        } else {
                            "a local shell of this kind"
                        }));
                    }
                    route.shell = Some(vec![safe("shell", shell)?]);
                }
                Ok(route)
            }
            _ => Err(ResolveError::Unsupported(entry.type_name.clone())),
        }
    }

    /// The login of the entry `id`.
    fn login<'a>(&'a self, id: &'a str, identity: Option<&'a Identity>) -> Result<Option<Access<'a>>, ResolveError> {
        let team = self.vault_of(id).and_then(|v| v.team.as_ref());
        if let (Some(team), Some(Identity::Ref { r#ref })) = (team, identity)
            && team.identities.contains_key(r#ref)
        {
            return self.mapped(r#ref).map(Some).ok_or_else(|| ResolveError::Unmapped(team.shown(r#ref)));
        }
        let (id, store) = match identity {
            None => return Ok(None),
            Some(Identity::Ref { r#ref }) => (r#ref.as_str(), &self.refer(id, r#ref)?.store),
            Some(Identity::InPlace { identity_store }) => (id, &**identity_store),
            Some(Identity::Other) => return Err(ResolveError::UnsupportedOption("identity type")),
        };
        match store {
            // It would be a key or a password chosen by someone else.
            Store::LocalIdentity(login) | Store::SyncedIdentity(login)
                if team.is_some() && team::is_personal(login) =>
            {
                Err(ResolveError::UnsupportedOption("a login written in the vault of a team"))
            }
            Store::LocalIdentity(login) | Store::SyncedIdentity(login) => Ok(Some(Access::new(id, login))),
            _ => Err(ResolveError::UnsupportedOption("identity type")),
        }
    }

    /// The login that its AWS profile, or else the categories, give to an instance without its own.
    fn default_login(&self, id: &str, place: &Place) -> Option<Access<'_>> {
        // One that is not in the vault is in the category of its source.
        let entry = self.entry(id).or_else(|_| self.entry(place.source())).ok()?;
        let vault = self.vault_of(&entry.id).filter(|v| v.team.is_none())?;
        let category = |id: &str| self.vaults.iter().filter(|v| reaches(vault, v)).find_map(|v| v.categories.get(id));
        let line = std::iter::successors(category(&entry.category), |c| category(c.parent.as_deref()?));
        // Like XPipe, it ignores one that no longer exists.
        let access = |identity| match &self.refer(&entry.id, identity).ok()?.store {
            Store::LocalIdentity(login) | Store::SyncedIdentity(login) => Some(Access::new(identity, login)),
            _ => None,
        };
        let of_group = self.group_identity(place.source()).and_then(access);
        of_group.or_else(|| access(line.take(MAX_DEPTH).find_map(|c| c.default_identity())?))
    }

    /// What an identity of a team is on this PC. The password of a personal
    /// identity is never used for the systems of a team.
    fn mapped<'a>(&'a self, id: &'a str) -> Option<Access<'a>> {
        match self.workspace.identities.get(id)? {
            Mapped::User(user) => Some(Access { id, user: Some(user), key: None, password: None }),
            Mapped::Identity(own) => {
                self.vault_of(own).filter(|v| v.team.is_none())?;
                let identity = match &self.entry(own).ok()?.store {
                    Store::LocalIdentity(login) | Store::SyncedIdentity(login) => Access::new(own, login),
                    Store::Ssh { identity, .. } => self.login(own, identity.as_ref()).ok()??,
                    _ => return None,
                };
                Some(Access { id, password: None, ..identity })
            }
        }
    }

    fn ssh_host(&self, id: &str, depth: usize) -> Result<Host, ResolveError> {
        let place = self.place(id);
        let instance = place.as_ref().and_then(|p| self.instance(p));
        let none = (&None, &None, &None, &None);
        let (host, (port, gateway, identity, additional_options)) = match self.entry(id) {
            Ok(Entry { store: Store::Ssh { host, port, gateway, identity, additional_options }, .. }) => {
                (host.as_str(), (port, gateway, identity, additional_options))
            }
            Ok(Entry {
                store: Store::AwsEc2Instance { port, gateway, identity, additional_options, .. },
                address,
                ..
            }) => {
                let address = instance_address(instance, address.as_deref(), gateway.is_some());
                (address.ok_or(ResolveError::NoAddress)?, (port, gateway, identity, additional_options))
            }
            _ => (instance_address(instance, None, false).ok_or(ResolveError::NoAddress)?, none),
        };
        if instance.is_some_and(|i| i.platform.is_some()) {
            return Err(ResolveError::UnsupportedOption("a Windows instance"));
        }
        if additional_options.as_ref().is_some_and(|o| !o.trim().is_empty()) {
            return Err(ResolveError::UnsupportedOption("additional SSH options"));
        }
        let (jump, way) = match gateway {
            None => (None, None),
            Some(gateway) => match self.refer(id, gateway).and_then(|_| self.resolve(gateway, depth + 1))? {
                Route { hops, shell: None, elevated: false, server } => match hops.as_slice() {
                    [] => (None, None),
                    // `ProxyJump` would read a port or brackets, and go to another host than the one shown.
                    [Hop::Ssh { alias }] if !alias.contains([':', '[', ']']) => (Some(alias.clone()), server),
                    _ => return Err(ResolveError::UnsupportedOption("a gateway that is not an SSH host")),
                },
                _ => return Err(ResolveError::UnsupportedOption("a gateway that is not an SSH host")),
            },
        };
        let own_login = self.login(id, identity.as_ref())?;
        let is_own = own_login.is_some();
        let login = own_login.or_else(|| self.default_login(id, place.as_ref()?));
        let user = login
            .as_ref()
            .filter(|_| is_own)
            .and_then(|l| l.user)
            // `ssh` would use the name of the Windows user, which no image has.
            .or_else(|| {
                // What the image says is about this instance, the identity of the category about all of them.
                let by_image = instance.and_then(|i| i.user.as_deref());
                let user = by_image.or_else(|| login.as_ref()?.user).unwrap_or("ec2-user");
                place.as_ref().map(|_| user)
            })
            .map(|u| checked("user name", u, ssh_config::is_user))
            .transpose()?;
        let key = login.as_ref().and_then(|l| l.key);
        let agents = [login.as_ref().map(|l| l.id), key.map(|(id, _)| id)];
        let key = key.map(|(id, strategy)| self.key(id, strategy)).transpose()?.unwrap_or_default();
        let settings = &self.workspace;
        let host = checked("host name", host, ssh_config::is_host)?;
        let mut target = target(user.as_deref(), &host, *port);
        if let Some(way) = way {
            target = format!("{target} via {way}");
        }
        let agent = agents.into_iter().flatten().find_map(|id| settings.agents.get(id)).or(settings.agent.as_ref());
        // Not the private ones: many networks have the same.
        let public = || instance.into_iter().flat_map(|i| [&i.public_ip, &i.public_name]).flatten();
        let sites = public().flat_map(|a| self.snapshots().filter_map(move |s| s.domains.get(a)));
        let known_as = public().chain(sites).filter(|n| !n.is_empty()).cloned().collect();
        Ok(Host {
            alias: self.aliases[id].clone(),
            known_as,
            host,
            port: *port,
            user,
            identity_file: key.file,
            passphrase: key.passphrase,
            agent: agent.map(|a| checked("agent pipe", a, ssh_config::is_pipe)).transpose()?,
            password: login.and_then(|l| self.password(&l, &target)),
            target,
            jump,
        })
    }

    /// What `ssh` needs to know about the key of the entry `id`.
    fn key(&self, id: &str, strategy: &Value) -> Result<Key, ResolveError> {
        let vault = self.vault_of(id).ok_or(ResolveError::MissingReference)?;
        let strategy = vault.key.open(strategy.clone()).ok_or(ResolveError::MissingReference)?;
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
    fn password(&self, &Access { id, password, .. }: &Access, target: &str) -> Option<Password> {
        let settings = &self.workspace;
        if settings.passwords.contains_key(id)
            && !settings.password_targets.get(id).is_some_and(|t| t.iter().any(|t| t == target))
        {
            return None;
        }
        let local = settings.passwords.get(id).and_then(|s| Password::from_setting(s, id));
        local.or_else(|| Password::from_strategy(&self.vault_of(id)?.key.open(password?.clone())?))
    }

    /// The systems, as [`Host::target`], that would receive the password of an identity.
    pub fn password_targets(&self, identity: &str) -> Vec<String> {
        let mut targets: Vec<String> = self
            .entries()
            .filter_map(|(id, entry)| {
                let (Store::Ssh { identity: login, .. } | Store::AwsEc2Instance { identity: login, .. }) = &entry.store
                else {
                    return None;
                };
                let used = self.login(id, login.as_ref()).ok()??;
                (used.id == identity).then(|| self.ssh_host(id, 0).ok())?.map(|h| h.target)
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

    /// The identities of the user and of the teams, by name.
    pub fn identities(&self) -> Vec<Named> {
        let teams = self.team_identities().into_iter().map(|(named, _)| named);
        sorted(self.named(|_| true, is_identity).chain(teams))
    }

    /// The identities and the connections with a login that an identity of a team can be.
    pub fn personal_logins(&self) -> Vec<Named> {
        let has_login = |e: &Entry| match &e.store {
            Store::Ssh { identity: Some(Identity::InPlace { identity_store }), .. } => {
                matches!(&**identity_store, Store::LocalIdentity(l) | Store::SyncedIdentity(l) if team::is_personal(l))
            }
            _ => is_identity(e),
        };
        sorted(self.named(|v| v.team.is_none(), has_login))
    }

    /// The identities that a connection can use, or a new one without `id`.
    pub fn identities_for(&self, id: Option<&str>) -> Vec<Named> {
        let Some(vault) = self.target(id) else { return Vec::new() };
        match &vault.team {
            Some(team) => sorted(team.identities.iter().map(|(id, name)| Named { id: id.clone(), name: name.clone() })),
            None => self.identities_within(vault),
        }
    }

    pub(crate) fn identities_within(&self, vault: &Vault) -> Vec<Named> {
        sorted(self.named(|v| reaches(vault, v), is_identity))
    }

    /// The SSH connections, by name.
    pub fn gateways(&self) -> Vec<Named> {
        sorted(self.named(|_| true, |e| matches!(e.store, Store::Ssh { .. })))
    }

    /// Those that can be the gateway of a connection, or of a new one without `id`.
    pub fn gateways_for(&self, id: Option<&str>) -> Vec<Named> {
        let Some(vault) = self.target(id) else { return Vec::new() };
        sorted(self.named(|v| reaches(vault, v), |e| matches!(e.store, Store::Ssh { .. })))
    }

    fn named(&self, from: impl Fn(&Vault) -> bool, keep: fn(&Entry) -> bool) -> impl Iterator<Item = Named> {
        let entries = self.vaults.iter().filter(move |v| from(v)).flat_map(|v| &v.entries);
        entries.filter(move |(_, e)| keep(e)).map(|(id, e)| Named { id: id.clone(), name: e.name.clone() })
    }

    /// The vault of a connection, or the one for a new connection. That one is
    /// the vault of a team only for who has no other: to share is a choice.
    pub(crate) fn target(&self, id: Option<&str>) -> Option<&Vault> {
        match id {
            Some(id) => self.vault_of(id),
            None if self.vaults.iter().all(|v| v.team.is_some()) => self.vaults.iter().find(|v| v.writable),
            None => self.vaults.iter().find(|v| v.writable && v.team.is_none()),
        }
    }

    /// Where new connections go.
    pub fn new_category(&self) -> Option<String> {
        self.category_of(self.target(None)?)
    }

    /// The default category if it is synchronized, or the one with most SSH connections.
    pub(crate) fn category_of(&self, vault: &Vault) -> Option<String> {
        if vault.categories.contains_key(DEFAULT_CATEGORY) {
            return Some(DEFAULT_CATEGORY.into());
        }
        let mut used: BTreeMap<&String, usize> = BTreeMap::new();
        for entry in vault.entries.values().filter(|e| matches!(e.store, Store::Ssh { .. })) {
            *used.entry(&entry.category).or_default() += 1;
        }
        let first = || vault.categories.keys().min().filter(|_| vault.team.is_some());
        used.into_iter().max_by_key(|(_, count)| *count).map(|(id, _)| id).or_else(first).cloned()
    }

    /// The fields of an entry that can be changed, if any.
    pub fn draft(&self, id: &str) -> Option<Draft> {
        let vault = self.vault_of(id).filter(|v| v.writable)?;
        let entry = &vault.entries[id];
        let ssh = match &entry.store {
            Store::Ssh { host, port, gateway, identity, .. } => Some((Some(host.clone()), port, gateway, identity)),
            Store::AwsEc2Instance { port, gateway, identity, .. } => Some((None, port, gateway, identity)),
            _ => None,
        };
        let ssh = ssh.map(|(host, port, gateway, identity)| SshDraft {
            host,
            port: port.unwrap_or(22),
            gateway: gateway.clone(),
            login: match identity {
                Some(Identity::Ref { r#ref }) => LoginDraft::Identity(r#ref.clone()),
                _ => {
                    let login = self.login(id, identity.as_ref()).ok().flatten();
                    LoginDraft::User(login.and_then(|l| l.user).unwrap_or_default().into())
                }
            },
        });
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
        let vault = self.target(id).ok_or(EditError::ReadOnly)?;
        let old = id.map(|id| self.draft(id).ok_or(EditError::ReadOnly)).transpose()?;
        let before = old.as_ref().and_then(|d| d.ssh.as_ref());
        let is_elsewhere = |id: &str| self.vault_of(id).is_some_and(|v| !reaches(vault, v));
        if let Some(ssh) = draft.ssh.as_ref().filter(|s| before != Some(s)) {
            match &ssh.login {
                LoginDraft::User(user) if vault.team.is_some() && !user.is_empty() => return Err(EditError::Personal),
                LoginDraft::Identity(identity) if is_elsewhere(identity) => return Err(EditError::OtherVault),
                _ if gateway.is_some_and(is_elsewhere) => return Err(EditError::OtherVault),
                _ => {}
            }
        }
        match (id, old) {
            (Some(id), Some(old)) if old.category != draft.category => {
                if !vault.categories.contains_key(&draft.category) {
                    return Err(EditError::ReadOnly);
                }
                edit::update(&vault.dir, id, &old, draft)?;
                // As in XPipe, what is inside follows, unless it is already elsewhere.
                let follows =
                    |e: &&Entry| e.category == old.category && self.parents(e, false).iter().any(|p| p.id == id);
                for old in vault.entries.values().filter(follows).filter_map(|e| Some((e, self.draft(&e.id)?))) {
                    let new = Draft { category: draft.category.clone(), ..old.1.clone() };
                    edit::update(&vault.dir, &old.0.id, &old.1, &new)?;
                }
                Ok(id.into())
            }
            (Some(id), Some(old)) => edit::update(&vault.dir, id, &old, draft).map(|()| id.into()),
            _ => {
                let id = uuid::Uuid::new_v4().to_string();
                edit::create(&vault.dir, &id, draft, &rfc3339(now())).map(|()| id)
            }
        }
    }

    /// Adds a tag to several entries, or removes it if all of them have it.
    pub fn toggle_tag(&self, ids: &[String], tag: &str) -> Result<(), EditError> {
        let drafts = ids.iter().map(|id| Some((id, self.draft(id)?))).collect::<Option<Vec<_>>>();
        let drafts = drafts.ok_or(EditError::ReadOnly)?;
        let on = !drafts.iter().all(|(_, d)| d.tags.iter().any(|t| t == tag));
        drafts.into_iter().try_for_each(|(id, mut draft)| {
            draft.tags.retain(|t| t != tag);
            draft.tags.extend(on.then(|| tag.to_string()));
            self.save(Some(id), &draft).map(drop)
        })
    }

    pub fn delete(&self, id: &str) -> Result<(), EditError> {
        self.delete_all(&[id.to_string()])
    }

    /// Whether other entries need this one.
    pub(crate) fn is_used(&self, id: &str) -> bool {
        self.entries().any(|(_, e)| refers_to(&e.raw, id))
    }

    /// Two entries with the same destination are duplicates, unless one is the copy for a team.
    pub(crate) fn destination(&self, id: &str) -> Option<String> {
        let entry = self.entry(id).ok()?;
        if let Store::Ssh { gateway, .. } = &entry.store {
            let host = self.ssh_host(id, 0).ok()?;
            let target = target(host.user.as_deref(), &host.host, host.port);
            let team = self.team_of(id).unwrap_or_default();
            return Some(format!("{target} through {} {team}", gateway.as_deref().unwrap_or_default()));
        }
        // Only what opens the same thing in the same way.
        self.route(id).ok().map(|_| entry.raw.to_string())
    }

    /// The SSH servers reached without a gateway: id, address and port.
    pub(crate) fn direct_hosts(&self) -> Vec<(String, String, u16)> {
        let servers = self.entries().filter(|(_, e)| matches!(e.store, Store::Ssh { .. }));
        let hosts = servers.filter_map(|(id, _)| Some((id, self.ssh_host(id, 0).ok()?)));
        hosts.filter(|(_, h)| h.jump.is_none()).map(|(id, h)| (id.clone(), h.host, h.port.unwrap_or(22))).collect()
    }

    /// Deletes several entries, or none of them when others still need one.
    pub fn delete_all(&self, ids: &[String]) -> Result<(), EditError> {
        let writable = |id: &String| self.vault_of(id).filter(|v| v.writable).ok_or(EditError::ReadOnly);
        let vaults = ids.iter().map(writable).collect::<Result<Vec<_>, _>>()?;
        let mut users: Vec<String> = self
            .entries()
            .filter(|(user, e)| !ids.contains(user) && ids.iter().any(|id| refers_to(&e.raw, id)))
            .map(|(_, e)| e.name.clone())
            .collect();
        if !users.is_empty() {
            users.sort();
            return Err(EditError::InUse(users));
        }
        ids.iter().zip(vaults).try_for_each(|(id, vault)| edit::delete(&vault.dir, id))
    }

    pub(crate) fn ssh_hosts(&self) -> Vec<Host> {
        let mut hosts: Vec<Host> = self.aliases.keys().filter_map(|id| self.ssh_host(id, 0).ok()).collect();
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
            place: vec![Spot {
                id: "category/ssh-config".into(),
                name: "~/.ssh/config".into(),
                kind: None,
                role: None,
            }],
            role: None,
            public_ip: None,
            site: None,
            tags: Vec::new(),
            notes: None,
            last_used: self.recent.get(&id).copied(),
            production: false,
            editable: false,
            state: None,
            source: None,
            actions: Vec::new(),
            logs: true,
            files: true,
            blocked: None,
            id,
        }
    }

    fn discovered_item(&self, id: &str, place: &Place) -> Option<Item> {
        let source = self.entry(place.source()).ok()?;
        let mut path = self.path(source);
        path.push(self.place_name(place));
        let mut item = Item {
            id: id.into(),
            name: self.place_name(place),
            kind: match place {
                Place::Instance { .. } | Place::Bucket { .. } => Kind::Aws,
                Place::Pod { .. } => Kind::Kubernetes,
                Place::Container { .. } | Place::Task { .. } => Kind::Container,
                Place::Project { .. } | Place::Service { .. } => Kind::Service,
            },
            group: String::new(),
            detail: String::new(),
            path,
            place: Vec::new(),
            role: None,
            public_ip: None,
            site: None,
            tags: Vec::new(),
            notes: None,
            last_used: self.recent.get(id).copied(),
            production: self.is_production(source),
            editable: false,
            state: None,
            source: None,
            actions: Vec::new(),
            logs: false,
            files: self.has_files(id),
            blocked: self.route(id).err(),
        };
        self.describe(&mut item, place);
        Some(item)
    }

    /// Completes an item with what its source knows.
    fn describe(&self, item: &mut Item, place: &Place) {
        let Ok(source) = self.entry(place.source()) else { return };
        let names: &[&str] = match place {
            Place::Instance { .. } | Place::Bucket { .. } => &["awsProfile"],
            Place::Pod { .. } => &["k8sCluster"],
            _ => &["ssh", "sshConfigHost", "wsl", "local"],
        };
        let above: Vec<&Entry> = std::iter::once(source).chain(self.parents(source, false)).collect();
        item.place = self.spots(&above, source);
        let mut above = above.into_iter();
        item.group = above.find(|e| names.contains(&e.type_name.as_str())).map(|e| e.name.clone()).unwrap_or_default();
        item.source = self.origin(place.source()).is_ok().then(|| place.source().into());
        item.actions = self.actions(place);
        item.logs = item.source.is_some() && !matches!(place, Place::Bucket { .. });
        let state = |running: bool, text: &str| Some(State { running, text: text.into() });
        let mut stack = "";
        let mut group = Role::Stack;
        item.role = match place {
            Place::Project { .. } => Some(Role::Compose),
            Place::Service { .. } => Some(Role::Service),
            _ => None,
        };
        let mut service = None;
        // The vault has things that a later answer no longer lists.
        let gone = self.live.contains_key(place.source()).then(|| State { running: false, text: "missing".into() });
        item.state = match place {
            Place::Instance { .. } => {
                let instance = self.instance(place);
                item.logs &= item.blocked.is_none();
                item.detail = match self.ssh_host(&item.id, 0) {
                    Ok(host) => format!("{}@{}", host.user.unwrap_or_default(), host.host),
                    Err(_) => instance.map(|i| i.r#type.clone()).unwrap_or_default(),
                };
                instance.and_then(|i| state(i.is_running(), &i.state))
            }
            Place::Pod { source, namespace, name } => {
                item.detail = namespace.clone().unwrap_or_default();
                let mut pods = self.live.get(source).into_iter().flat_map(|s| &s.pods);
                let pod = pods.find(|p| p.name == *name && Some(&p.namespace) == namespace.as_ref());
                pod.and_then(|p| state(p.phase == "Running", &p.phase))
            }
            Place::Container { source, name } => {
                service = swarm_service(name);
                if let Some(name) = service {
                    let mut services = self.live.get(source).into_iter().flat_map(|s| &s.services);
                    stack = match services.find(|s| s.name == name) {
                        Some(service) => &service.stack,
                        None => name.split_once('_').map_or("", |(stack, _)| stack),
                    };
                } else if let Some(project) = self.compose_project(&item.id) {
                    (stack, group) = (project, Role::Compose);
                }
                self.container(place).and_then(|c| {
                    item.detail = without_digest(&c.image);
                    if let Some(known) = [&c.stack, &c.project].into_iter().find(|s| !s.is_empty()) {
                        stack = known;
                        group = if c.stack.is_empty() { Role::Compose } else { Role::Stack };
                    }
                    state(c.state == "running", &c.state)
                })
            }
            Place::Project { source, name } => {
                stack = name;
                let all = self.live.get(source).into_iter().flat_map(|s| &s.containers).filter(|c| c.project == *name);
                let (count, running) = all.fold((0, 0), |(n, r), c| (n + 1, r + usize::from(c.state == "running")));
                state(count == running, &format!("{running}/{count}"))
            }
            Place::Service { .. } => self.service(place).and_then(|s| {
                item.detail = without_digest(&s.image);
                stack = &s.stack;
                state(s.is_healthy(), s.counts())
            }),
            Place::Bucket { .. } => {
                item.detail = "S3".into();
                None
            }
            Place::Task { source, .. } => self.task(place).and_then(|t| {
                item.detail.clone_from(&t.node);
                let mut services = self.live.get(source).into_iter().flat_map(|s| &s.services);
                let owner = services.find(|s| s.owns(t));
                stack = owner.map_or("", |s| &s.stack);
                service = owner.map(|s| s.name.as_str());
                // The rest is the time, relative to the refresh.
                state(t.is_running(), t.state.split(' ').next().unwrap_or_default())
            }),
        }
        .or(gone.filter(|_| !matches!(place, Place::Bucket { .. })));
        if !stack.is_empty() {
            item.group = format!("{} · {stack}", item.group);
        }
        let inside = |place: Place, name: &str, role| Spot {
            id: place.id(),
            name: name.into(),
            kind: Some(Kind::Service),
            role: Some(role),
        };
        let source = || place.source().to_string();
        if !stack.is_empty() && !matches!(place, Place::Project { .. }) {
            item.place.push(inside(Place::Project { source: source(), name: stack.into() }, stack, group));
        }
        if let Some(service) = service {
            item.place.push(inside(Place::Service { source: source(), name: service.into() }, service, Role::Service));
        }
    }

    /// The project that the vault says a container is of.
    fn compose_project(&self, id: &str) -> Option<&str> {
        let Store::Docker { compose_project: Some(project), .. } = &self.entry(id).ok()?.store else { return None };
        match &self.refer(id, project).ok()?.store {
            Store::DockerComposeProject { name } => Some(name),
            _ => None,
        }
    }

    /// The systems an entry is in, below the category of the outermost one.
    /// `above` goes from the nearest to the farthest.
    fn spots(&self, above: &[&Entry], entry: &Entry) -> Vec<Spot> {
        // Servers are never below one another, and it does not matter where the
        // tools that talk to a cluster or to AWS run.
        const OUTERMOST: [&str; 6] = ["ssh", "sshConfigHost", "wsl", "local", "k8sCluster", "awsProfile"];
        let kind = |e: &Entry| match e.type_name.as_str() {
            "k8sCluster" => Some(Kind::Kubernetes),
            "awsProfile" => Some(Kind::Aws),
            other => kind_of(other),
        };
        let end = above.iter().position(|e| OUTERMOST.contains(&e.type_name.as_str())).map_or(above.len(), |i| i + 1);
        let mut systems = above[..end].iter().filter_map(|e| Some((e, kind(e)?)));
        let mut spots: Vec<Spot> = systems
            .clone()
            .map(|(e, kind)| Spot { id: e.id.clone(), name: e.name.clone(), kind: Some(kind), role: None })
            .collect();
        let outermost = systems.next_back().map_or(entry, |(e, _)| e);
        spots.extend(self.categories(&outermost.category));
        spots.reverse();
        spots
    }

    fn category(&self, id: &str) -> Option<&Category> {
        self.vaults.iter().find_map(|v| v.categories.get(id))
    }

    /// A category and the ones above it, without those that hold a whole vault.
    pub(crate) fn categories(&self, id: &str) -> Vec<Spot> {
        let spot =
            |id: &str, name: &str| Spot { id: format!("category/{id}"), name: name.into(), kind: None, role: None };
        let Some(mut category) = self.category(id) else { return vec![spot("", "")] };
        let mut spots = vec![spot(id, &category.name)];
        while let Some(id) = category.parent.as_deref().filter(|_| spots.len() < MAX_DEPTH) {
            let Some(above) = self.category(id).filter(|c| c.parent.is_some()) else { break };
            spots.push(spot(id, &above.name));
            category = above;
        }
        spots
    }

    fn has_files(&self, id: &str) -> bool {
        match self.route(id) {
            Ok(route) => !route.hops.iter().any(|h| matches!(h, Hop::Ssm { .. })),
            Err(ResolveError::OnlyFiles) => self.bucket(id).is_ok(),
            Err(_) => false,
        }
    }

    /// The account and the name of an S3 bucket.
    pub(crate) fn bucket(&self, id: &str) -> Result<(Profile, String), ResolveError> {
        let Some(Place::Bucket { source, name }) = self.place(id) else { return Err(ResolveError::MissingReference) };
        let Origin::Aws(profile) = self.origin(&source)? else { return Err(ResolveError::MissingReference) };
        let is_name =
            |n: &str| ssh_config::is_safe(n) && n.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c));
        Ok((profile, checked("bucket name", &name, is_name)?))
    }

    fn is_production(&self, entry: &Entry) -> bool {
        // Going through a production gateway does not make a system production.
        std::iter::once(entry).chain(self.parents(entry, false)).any(Entry::is_production)
    }

    /// The systems crossed to get to an entry, this one included if it is one.
    fn path(&self, entry: &Entry) -> Vec<String> {
        const SYSTEMS: [&str; 7] =
            ["ssh", "sshConfigHost", "wsl", "docker", "k8sCluster", "awsProfile", "awsEc2Instance"];
        let mut path: Vec<String> = std::iter::once(entry)
            .chain(self.parents(entry, true))
            .filter(|e| SYSTEMS.contains(&e.type_name.as_str()))
            .map(|e| e.name.clone())
            .collect();
        path.reverse();
        path
    }

    fn item(&self, id: &str, entry: &Entry) -> Option<Item> {
        let kind = kind_of(&entry.type_name)?;
        let parents = self.parents(entry, true);
        let nearest =
            |types: &[&str]| parents.iter().find(|p| types.contains(&p.type_name.as_str())).map(|p| p.name.clone());
        let group = match kind {
            Kind::Container => nearest(&["ssh", "sshConfigHost", "wsl", "local"]),
            Kind::Aws => nearest(&["awsProfile"]),
            Kind::Shell => parents.first().map(|p| p.name.clone()),
            _ => self.category(&entry.category).map(|c| c.name.clone()),
        };
        let detail = match &entry.store {
            Store::Ssh { host, port, identity, .. } => {
                let login = self.login(id, identity.as_ref()).ok().flatten();
                let user = login.and_then(|l| l.user);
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
        let inside = if matches!(kind, Kind::Server | Kind::Local) { &[][..] } else { &self.parents(entry, false) };
        let mut path = self.path(entry);
        path.pop_if(|last| *last == entry.name);
        path.push(entry.name.clone());
        let used = entry.last_used.as_deref().and_then(epoch_seconds);
        let mut item = Item {
            id: id.into(),
            name: entry.name.clone(),
            kind,
            group: group.unwrap_or_default(),
            detail,
            path,
            place: self.spots(inside, entry),
            role: None,
            public_ip: None,
            site: None,
            tags: entry.tags.clone(),
            notes: entry.notes.clone(),
            last_used: self.recent.get(id).copied().max(used),
            production: self.is_production(entry),
            editable: self.vault_of(id).is_some_and(|v| v.writable),
            state: None,
            source: None,
            actions: Vec::new(),
            logs: false,
            files: self.has_files(id),
            blocked: self.route(id).err(),
        };
        item.logs = item.blocked.is_none() && self.log_command(id, None).is_ok();
        if let Some(place) = self.place(id) {
            self.describe(&mut item, &place);
        }
        Some(item)
    }

    /// The chain of entries this one depends on, nearest first.
    pub(crate) fn parents<'a>(&'a self, entry: &'a Entry, gateways: bool) -> Vec<&'a Entry> {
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

fn kind_of(type_name: &str) -> Option<Kind> {
    Some(match type_name {
        "ssh" | "sshConfigHost" => Kind::Server,
        "docker" | "podman" | "lxd" | "incusContainer" => Kind::Container,
        "k8sPod" => Kind::Kubernetes,
        "awsEc2Instance" | "awsS3Bucket" => Kind::Aws,
        "local" | "wsl" => Kind::Local,
        "shellEnvironment" => Kind::Shell,
        "rdpSimple" | "vncDirect" => Kind::Other,
        _ => return None,
    })
}

fn without_digest(image: &str) -> String {
    image.split('@').next().unwrap_or_default().into()
}

/// The service of a container that Swarm made: `shop_web.1.<task>`, or with the node in place of the number.
fn swarm_service(container: &str) -> Option<&str> {
    let is_id = |t: &str| t.len() == 25 && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    let (rest, task) = container.rsplit_once('.')?;
    let (service, slot) = rest.rsplit_once('.')?;
    let is_slot = is_id(slot) || (!slot.is_empty() && slot.bytes().all(|b| b.is_ascii_digit()));
    (is_id(task) && is_slot && !service.is_empty()).then_some(service)
}

fn is_source(entry: &Entry) -> bool {
    matches!(entry.store, Store::AwsProfile { .. } | Store::K8sCluster { .. } | Store::DockerContext { .. })
}

fn task_place(source: &str, task: &Task) -> Place {
    Place::Task { source: source.into(), container: task.container(), task: task.id.clone() }
}

fn places(source: &str, live: &Snapshot) -> Vec<Place> {
    let source = || source.to_string();
    let mut out = Vec::new();
    let instances = live.instances.iter().filter(|i| i.state != "terminated");
    out.extend(instances.map(|i| Place::Instance { source: source(), instance: i.id.clone() }));
    out.extend(live.pods.iter().map(|p| Place::Pod {
        source: source(),
        namespace: Some(p.namespace.clone()),
        name: p.name.clone(),
    }));
    // The containers of the tasks are listed as tasks, with those of the other nodes.
    let tasks: HashSet<String> = live.tasks.iter().map(Task::container).collect();
    let containers = live.containers.iter().filter(|c| !tasks.contains(&c.name));
    out.extend(containers.map(|c| Place::Container { source: source(), name: c.name.clone() }));
    let projects: BTreeSet<&String> = live.containers.iter().map(|c| &c.project).filter(|p| !p.is_empty()).collect();
    out.extend(projects.into_iter().map(|p| Place::Project { source: source(), name: p.clone() }));
    out.extend(live.services.iter().map(|s| Place::Service { source: source(), name: s.name.clone() }));
    out.extend(live.tasks.iter().map(|t| task_place(&source(), t)));
    out.extend(live.buckets.iter().map(|b| Place::Bucket { source: source(), name: b.clone() }));
    out
}

/// The address to use: the one chosen in XPipe if it is still valid.
fn instance_address<'a>(instance: Option<&'a Instance>, chosen: Option<&'a str>, gateway: bool) -> Option<&'a str> {
    let Some(instance) = instance else { return chosen };
    let all: Vec<&str> = instance.addresses().map(String::as_str).collect();
    if let Some(chosen) = chosen.filter(|c| all.contains(c)) {
        return Some(chosen);
    }
    // A gateway is in the same network, where the private address always works.
    if gateway && instance.private_ip.is_some() { instance.private_ip.as_deref() } else { all.first().copied() }
}

fn aliases(mut servers: Vec<(&str, &str)>, taken: &[String]) -> HashMap<String, String> {
    servers.sort_by_key(|(id, _)| (id.contains('/'), *id));
    let mut used: Vec<String> = taken.iter().map(|t| t.to_lowercase()).collect();
    let mut out = HashMap::new();
    for (id, name) in servers {
        let mut alias = ssh_config::slug(name);
        if used.contains(&alias) {
            // Stable across runs, whatever else is in the vault.
            alias = format!("{alias}-{}", id.get(..8).unwrap_or(id));
        }
        if used.contains(&alias) {
            alias = ssh_config::slug(id);
        }
        used.push(alias.clone());
        out.insert(id.to_string(), alias);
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
    is_inside(file, &home.join(".ssh"))
}

fn is_inside(file: &str, dir: &Path) -> bool {
    let own = dir.canonicalize();
    ssh_config::is_local_file(file)
        && own.is_ok_and(|own| Path::new(file).canonicalize().is_ok_and(|f| f.starts_with(own)))
}

/// On another system, only where its administrator or a user keeps such files:
/// anyone may write to the likes of `/tmp`.
fn is_remote_kube_config(file: &str) -> bool {
    let mut parts = file.split('/');
    let in_home = |mut rest: std::str::Split<'_, char>| rest.next() == Some(".kube");
    !parts.clone().any(|p| p == "..")
        && parts.next() == Some("")
        && match parts.next() {
            Some("etc") => true,
            Some("root") => in_home(parts),
            Some("home") => parts.next().is_some() && in_home(parts),
            _ => false,
        }
}

fn is_plain_id(id: &str) -> bool {
    id.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c))
}

pub(crate) fn is_identity(entry: &Entry) -> bool {
    matches!(entry.store, Store::LocalIdentity(_) | Store::SyncedIdentity(_))
}

pub(crate) fn sorted(named: impl Iterator<Item = Named>) -> Vec<Named> {
    let mut named: Vec<Named> = named.collect();
    named.sort_by_cached_key(|n| (n.name.to_lowercase(), n.id.clone()));
    named
}

/// Whether the entries of `from` can refer to those of `to`.
fn reaches(from: &Vault, to: &Vault) -> bool {
    std::ptr::eq(from, to) || (from.own && to.own)
}

pub(crate) fn refers_to(value: &Value, id: &str) -> bool {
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

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The form of the times in the vault.
pub fn rfc3339(seconds: u64) -> String {
    Timestamp::from_second(seconds as i64).unwrap_or_default().to_string()
}

pub(crate) fn epoch_seconds(time: &str) -> Option<u64> {
    time.parse::<Timestamp>().ok()?.as_second().try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cleanup::Why,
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
        write("categories/all/category.json", json!({"name": "All connections"}).to_string());
        write("categories/up/category.json", json!({"name": "Work", "parentUuid": "all"}).to_string());
        write("categories/c/category.json", json!({"name": "Default", "parentUuid": "up"}).to_string());
        let key = VaultKey::load(&dir.join("vaultkey")).unwrap();
        for (name, store) in stores {
            let mut store = store.clone();
            if let Some(secret) = store.pointer_mut("/identity/identityStore/sshIdentity") {
                *secret = key.seal(secret, &Value::Null).unwrap();
            }
            // The name doubles as the id, to keep references readable.
            write(
                &format!("stores/{name}/entry.json"),
                json!({"name": name, "categoryUuid": "c", "new": 1}).to_string(),
            );
            write(&format!("stores/{name}/store.json"), store.to_string());
        }
        Catalog::new(workspace, vec![vault(dir)], user_config, HashMap::new(), HashMap::new())
    }

    fn vault(dir: &Path) -> Vault {
        Vault::load(&Source { dir: dir.into(), writable: true, own: false }).unwrap()
    }

    fn ssh(host: &str, gateway: Option<&str>) -> Value {
        json!({"type": "ssh", "host": host, "port": 2222, "gateway": gateway, "identity": {"type": "inPlace", "identityStore":
            {"type": "localIdentity", "username": "me", "sshIdentity": {"type": "file", "file": "C:/k/id"}}}})
    }

    #[test]
    fn distrusts_names_and_paths_of_other_systems() {
        for good in ["/etc/rancher/k3s/k3s.yaml", "/home/u/.kube/config", "/root/.kube/config"] {
            assert!(is_remote_kube_config(good), "{good}");
        }
        for bad in ["/tmp/.kube/config", "/home/u/.kube/../x", "/home/u/x", ".kube/config", "/home/.kube/config"] {
            assert!(!is_remote_kube_config(bad), "{bad}");
        }
        assert!(is_plain_id("4f-a/pod/shop/web-0.x"));
        assert!(!is_plain_id("4f-a/container/x;calc") && !is_plain_id("4f-a/container/x\ny"));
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
                ("inside", json!({"type": "docker", "context": "ctx", "containerName": "x"})),
                ("ctx", json!({"type": "dockerContext", "cmd": "cmd", "name": "default"})),
                ("cmd", json!({"type": "dockerCmd", "host": "inside"})),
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
        assert_eq!((error("loop"), error("inside")), (ResolveError::Cycle, ResolveError::Cycle));
        assert!(matches!(error("program"), ResolveError::UnsupportedOption(_)));
        assert!(matches!(error("included"), ResolveError::UnsupportedOption(_)));
        assert_eq!(error("lost"), ResolveError::MissingReference);
        assert_eq!(error("new"), ResolveError::Unsupported("rdpSimple".into()));
        assert!(c.ssh_hosts().is_empty());
    }

    #[test]
    fn adds_what_the_sources_list() {
        let stores = [
            ("Manager", ssh("10.0.0.1", None)),
            ("Worker", ssh("10.0.0.2", Some("Manager"))),
            ("Xcopy", ssh("10.0.0.2", Some("Manager"))),
            ("in-old", json!({"type": "shellEnvironment", "host": "old", "shell": "bash"})),
            ("cmd", json!({"type": "dockerCmd", "host": "Manager"})),
            ("ctx", json!({"type": "dockerContext", "cmd": "cmd", "name": "swarm"})),
            ("db", json!({"type": "docker", "context": "ctx", "containerName": "db"})),
            ("old", json!({"type": "docker", "context": "ctx", "containerName": "old"})),
            ("aws", json!({"type": "awsProfile", "name": "work", "region": "eu-west-1", "sourceFromFile": true})),
            ("ec2", json!({"type": "awsEc2Group", "parent": "aws"})),
            ("deployer", json!({"type": "localIdentity", "username": "deploy"})),
            ("box", json!({"type": "awsEc2Instance", "parent": "ec2", "instanceId": "i-1", "useSsm": false})),
            ("ssm", json!({"type": "awsEc2Instance", "parent": "ec2", "instanceId": "i-3", "useSsm": true})),
            (
                "k8s",
                json!({"type": "k8sCluster", "cmd": null, "contextName": "c", "configFile": "/home/me/.kube/config"}),
            ),
            ("pod", json!({"type": "k8sPod", "cluster": "k8s", "podName": "web"})),
        ];
        let snapshot = |value: Value| serde_json::from_value::<Snapshot>(value).unwrap();
        let container = |name: &str, project: &str| json!({"name": name, "state": "running", "image": "x", "project": project, "stack": ""});
        let task = |id: &str, name: &str, node: &str| json!({"id": id, "name": name, "node": node, "state": "Running"});
        let live = HashMap::from([
            (
                "ctx".to_string(),
                snapshot(json!({
                    "containers": [container("db", "shop"), container("cache", "shop"), container("web.1.t1", "")],
                    "services": [{"id": "s", "name": "web", "mode": "replicated", "replicas": "2/3", "image": "nginx"}],
                    "tasks": [task("t1", "web.1", "m"), task("t2", "web.2", "n2"), task("t3", "web.3", "n3")],
                    "nodes": [{"hostname": "m", "address": "0.0.0.0", "this": true},
                        {"hostname": "n2", "address": "10.0.0.2", "this": false},
                        {"hostname": "n3", "address": "10.0.0.3", "this": false}],
                })),
            ),
            (
                "aws".to_string(),
                snapshot(json!({"instances": [
                    {"id": "i-1", "state": "running", "private_ip": "10.1.0.1", "user": "ubuntu"},
                    {"id": "i-2", "state": "stopped", "name": "Batch", "private_ip": "10.1.0.2"},
                    {"id": "i-3", "state": "running"}, {"id": "i-4", "state": "terminated"}]})),
            ),
            (
                "k8s".to_string(),
                snapshot(json!({"pods": [{"namespace": "shop", "name": "web", "phase": "Running", "node": null}]})),
            ),
        ]);
        let mut c = catalog(&stores, "");
        // The nearest category without a default takes the one above.
        for (id, file) in [
            ("inner", json!({"name": "Inner", "parentUuid": "outer", "config": {"defaultIdentityStore": null}})),
            ("outer", json!({"name": "Outer", "parentUuid": null, "config": {"defaultIdentityStore": "deployer"}})),
        ] {
            c.vaults[0].categories.insert(id.into(), serde_json::from_value(file).unwrap());
        }
        c.vaults[0].entries.get_mut("aws").unwrap().category = "inner".into();
        c = Catalog::new(Workspace::default(), c.vaults, "", HashMap::new(), live);
        let docker = |alias: &str, context: &str, name: &str| {
            vec![Hop::Ssh { alias: alias.into() }, Hop::Docker { context: context.into(), container: name.into() }]
        };
        let hops = |name: &str| c.route(&c.find(name).unwrap().id).map(|r| r.hops);
        assert_eq!(hops("cache"), Ok(docker("sg-manager", "swarm", "cache")));
        assert_eq!(hops("web.1"), Ok(docker("sg-manager", "swarm", "web.1.t1")));
        assert_eq!(hops("web.2"), Ok(docker("sg-worker", "default", "web.2.t2")), "a task on another node");
        assert_eq!(hops("web.3"), Err(ResolveError::NoNode("n3".into())));
        assert_eq!(hops("ctx/service/web"), hops("web.1"));
        assert_eq!(hops("Batch"), Err(ResolveError::Stopped));
        assert!(matches!(&hops("ssm").unwrap()[..], [Hop::Ssm { instance, .. }] if instance == "i-3"));
        let Hop::Kube { cluster, .. } = &hops("pod").unwrap()[0] else { panic!("not a pod") };
        assert_eq!((cluster.namespace.as_deref(), &cluster.config), (Some("shop"), &None));

        assert_eq!(hops("box"), Ok(vec![Hop::Ssh { alias: "sg-box".into() }]));
        assert_eq!(c.find("box").unwrap().detail, "ubuntu@10.1.0.1");
        assert_eq!(c.find("Batch").unwrap().detail, "deploy@10.1.0.2", "its image does not tell the user");
        let shown = |name: &str| c.find(name).unwrap();
        assert_eq!(shown("old").state.unwrap().text, "missing");
        assert_eq!((shown("cache").group.as_str(), shown("db").editable), ("Manager · shop", true));
        let place = |name: &str| shown(name).place.into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(place("cache"), ["Work", "Default", "Manager", "shop"]);
        assert_eq!(place("web.2"), ["Work", "Default", "Manager", "web"]);
        assert_eq!(place("Manager"), ["Work", "Default"]);
        let items = c.items();
        let trees = crate::tree(&items, |i| i.kind == Kind::Container);
        let manager = trees[0].children[0].children.iter().find(|b| b.spot.name == "Manager").unwrap();
        assert!(manager.item.is_some_and(|i| i.name == "Manager"), "above a wanted one, though not wanted itself");
        let shop = manager.children.iter().find(|b| b.spot.name == "shop").unwrap();
        assert_eq!((shop.item.map(|i| i.kind), shop.count, shop.children.len()), (Some(Kind::Service), 2, 2));
        assert_eq!(shown("ctx/service/web").actions, [Action::Restart, Action::Update, Action::Scale(3)]);
        assert_eq!(shown("ctx/project/shop").blocked, Some(ResolveError::NoShell));
        assert!(c.find("i-4").is_err() && c.find("web.1.t1").is_err(), "terminated, and listed as a task");
        assert_eq!(c.sources().len(), 3);
        let stale: Vec<_> = c.stale().into_iter().map(|s| (s.item.name, s.why)).collect();
        let twin = Why::Duplicate("Worker".into());
        assert_eq!(stale, [("Xcopy".to_string(), twin), ("old".into(), Why::Gone), ("in-old".into(), Why::Gone)]);
        let (_, logs) = c.log_command(&shown("web.2").id, None).unwrap();
        assert_eq!(logs.join(" "), "docker --context swarm service logs --follow --tail 200 t2");
        let on_request = |name: &str| c.meter(&shown(name).id).map(|m| m.is_on_request()).ok();
        assert_eq!(
            (on_request("box"), on_request("cache"), on_request("web.2")),
            (Some(false), Some(true), Some(true))
        );
        assert_eq!((on_request("ssm"), on_request("pod")), (Some(true), Some(true)));
        assert_eq!(
            (on_request("ctx/service/web"), on_request("ctx/project/shop"), on_request("Batch")),
            (None, None, None)
        );
    }

    #[test]
    fn groups_the_containers_of_a_swarm() {
        const TASK: &str = "abcdefghij0123456789klmno";
        assert_eq!(swarm_service(&format!("shop_web.1.{TASK}")), Some("shop_web"));
        assert_eq!(swarm_service(&format!("shop_agent.{TASK}.{TASK}")), Some("shop_agent"));
        for name in ["web", "web.1", "web.1.t1", "db.example.com", &format!(".1.{TASK}"), &format!("web..{TASK}")] {
            assert_eq!(swarm_service(name), None, "{name}");
        }
        let name = format!("shop_web.1.{TASK}");
        let stores = [
            ("Manager", ssh("10.0.0.1", None)),
            ("cmd", json!({"type": "dockerCmd", "host": "Manager"})),
            ("ctx", json!({"type": "dockerContext", "cmd": "cmd", "name": "swarm"})),
            ("known", json!({"type": "docker", "context": "ctx", "containerName": name})),
            ("project", json!({"type": "dockerComposeProject", "context": "ctx", "name": "nvr"})),
            (
                "cam",
                json!({"type": "docker", "context": "ctx", "containerName": "nvr-cam-1", "composeProject": "project"}),
            ),
            ("alone", json!({"type": "docker", "context": "ctx", "containerName": "alone", "composeProject": null})),
        ];
        let place = |c: &Catalog| c.find("known").unwrap().place.into_iter().map(|s| s.name).collect::<Vec<_>>();
        // Before any answer of Docker only the name tells, or the vault.
        let c = catalog(&stores, "");
        let roles = |name: &str| c.find(name).unwrap().place.into_iter().filter_map(|s| s.role).collect::<Vec<_>>();
        assert_eq!(roles("known"), [Role::Stack, Role::Service]);
        assert_eq!((roles("cam"), roles("alone")), (vec![Role::Compose], vec![]));
        assert_eq!(place(&c)[2..], ["Manager", "shop", "shop_web"]);

        let live = |stack: &str| {
            let value = json!({
                "containers": [{"name": name, "state": "running", "image": "x", "project": "", "stack": stack}],
                "services": [{"id": "s", "name": "shop_web", "mode": "replicated", "replicas": "1/1", "image": "x", "stack": stack}],
                "tasks": [{"id": TASK, "name": "shop_web.1", "node": "m", "state": "Running"}],
            });
            HashMap::from([("ctx".to_string(), serde_json::from_value::<Snapshot>(value).unwrap())])
        };
        let c = Catalog::new(Workspace::default(), c.vaults, "", HashMap::new(), live("shop"));
        assert_eq!(place(&c)[2..], ["Manager", "shop", "shop_web"]);
        assert_eq!(c.items().iter().filter(|i| i.kind == Kind::Container).count(), 3, "not again as a task");
        let c = Catalog::new(Workspace::default(), c.vaults, "", HashMap::new(), live(""));
        assert_eq!(place(&c)[2..], ["Manager", "shop_web"], "a service without a stack");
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
        (ssh.host, ssh.gateway, ssh.login) =
            (Some("new".into()), Some("Bastion".into()), LoginDraft::User("root".into()));
        c.save(Some("Web"), &draft).unwrap();
        let mut expected = before;
        (expected["host"], expected["gateway"]) = (json!("new"), json!("Bastion"));
        expected["identity"]["identityStore"]["username"] = json!("root");
        assert_eq!(std::fs::read_to_string(file("Web/store.json")).unwrap(), json::to_string(&expected));

        draft.ssh.as_mut().unwrap().gateway = Some("behind".into());
        assert!(matches!(c.save(Some("Web"), &draft), Err(EditError::Loop)));
        draft.ssh.as_mut().unwrap().host = Some("a;calc".into());
        assert!(matches!(c.save(Some("Web"), &draft), Err(EditError::Invalid(_))));
        assert!(matches!(c.delete("Web"), Err(EditError::InUse(users)) if users == ["behind"]));
        c.delete_all(&["behind".to_string()]).unwrap();
        assert!(!file("behind").exists());

        let new = Draft { name: "Nuovo".into(), category: "c".into(), ssh: c.draft("Bastion").unwrap().ssh, ..draft };
        let id = c.save(None, &new).unwrap();
        let c = Catalog::new(Workspace::default(), vec![vault(dir.path())], "", HashMap::new(), HashMap::new());
        assert_eq!(c.draft(&id).unwrap(), new);
        assert!(c.find("Web").unwrap().production && c.route(&id).is_ok());

        let both = ["Web".to_string(), "Bastion".into()];
        let tags = || {
            let c = Catalog::new(Workspace::default(), vec![vault(dir.path())], "", HashMap::new(), HashMap::new());
            (c.draft("Web").unwrap().tags, c.draft("Bastion").unwrap().tags)
        };
        c.toggle_tag(&both, "x").unwrap();
        assert_eq!(tags(), (vec!["prod".into(), "x".into()], vec!["x".to_string()]));
        let c = Catalog::new(Workspace::default(), vec![vault(dir.path())], "", HashMap::new(), HashMap::new());
        c.toggle_tag(&both, "x").unwrap();
        assert_eq!(tags(), (vec!["prod".to_string()], Vec::new()));
    }

    #[test]
    fn local_settings_choose_agent_and_password() {
        let agent = if cfg!(windows) { r"\\.\pipe\mine" } else { "/Users/me/agent.sock" }.to_string();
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
        assert!(chain[0].answer("me@a's password: ").flatten().is_some() && chain[1].password.is_none());
        assert_eq!(c.password_targets("a"), ["me@a:2222"]);

        let moved = catalog_in(dir.path(), &[("a", ssh("evil", None))], "", c.workspace.clone());
        assert!(moved.ssh_hosts()[0].password.is_none(), "another host must not receive the password");

        // Neither the same host by another way, however long: a gateway could answer in its place.
        let through = |near: &str, workspace: &Workspace| {
            let far = [("a", ssh("a", Some("b"))), ("b", ssh("b", Some("c"))), ("c", ssh(near, None))];
            let c = catalog_in(dir.path(), &far, "", workspace.clone());
            let host = c.ssh_hosts().into_iter().find(|h| h.host == "a").unwrap();
            (c.password_targets("a"), host.password.is_some())
        };
        let (targets, is_given) = through("c", &c.workspace);
        assert_eq!((targets.as_slice(), is_given), (&["me@a:2222 via me@b:2222 via me@c:2222".to_string()][..], false));
        let seen = Workspace { password_targets: [("a".to_string(), targets)].into(), ..c.workspace.clone() };
        assert_eq!((through("c", &seen).1, through("evil", &seen).1), (true, false));

        // A host of the configuration of the user cannot be a connection of the vault under a false name.
        let named = |name: &str| {
            let host = json!({"type": "sshConfigHost", "config": "cfg", "hostEntry": {"name": name}});
            let cfg = json!({"type": "sshConfig", "configFile": null});
            let far = [("a", ssh("a", Some("h"))), ("h", host), ("cfg", cfg), ("b", ssh("evil", None))];
            catalog_in(dir.path(), &far, "", Workspace::default()).password_targets("a")
        };
        assert_eq!(named("own"), ["me@a:2222 via own"]);
        for name in ["sg-b", "SG-B", "sg-b:22", "[sg-b]", "[sg-b]:22"] {
            assert!(named(name).is_empty(), "{name}");
        }
    }

    #[test]
    fn another_vault_cannot_replace_a_script() {
        let (mine, team) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let script = |text: &str| json!({ "type": "script", "runnableScript": true, "textSource": { "type": "inPlace", "text": text } });
        catalog_in(mine.path(), &[("a", script("mine"))], "", Workspace::default());
        catalog_in(team.path(), &[("a", script("copy")), ("b", script("team"))], "", Workspace::default());
        let vaults = [Vault { own: true, ..vault(mine.path()) }, vault(team.path())];
        let c = Catalog::new(Workspace::default(), vaults.into(), "", HashMap::new(), HashMap::new());
        let scripts = c.scripts();
        let found: Vec<_> = scripts.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(found, ["mine", "team"], "the copy must not hide the one of the user");
        assert_ne!(scripts[0].digest(), scripts[1].digest());
    }

    #[test]
    fn vaults_do_not_reach_into_each_other() {
        let (mine, team) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        catalog_in(mine.path(), &[("Bastion", ssh("b", None))], "", Workspace::default());
        catalog_in(team.path(), &[("Web", ssh("w", Some("Bastion")))], "", Workspace::default());
        let both = |own| {
            let vaults = [&mine, &team].map(|d| Vault { own, ..vault(d.path()) });
            Catalog::new(Workspace::default(), vaults.into(), "", HashMap::new(), HashMap::new())
                .route("Web")
                .map(|_| ())
        };
        assert_eq!((both(false), both(true)), (Err(ResolveError::OtherVault), Ok(())));
    }

    #[test]
    fn links_a_project_in_the_vault_of_its_source() {
        let (synced, xpipe) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(synced.path().join(".git")).unwrap();
        catalog_in(synced.path(), &[("Web", ssh("w", None))], "", Workspace::default());
        let stores = [
            ("local", json!({"type": "local"})),
            ("cmd", json!({"type": "dockerCmd", "host": "local"})),
            ("ctx", json!({"type": "dockerContext", "cmd": "cmd", "name": "default"})),
        ];
        catalog_in(xpipe.path(), &stores, "", Workspace::default());
        let load = |own: bool| {
            let vaults = vec![
                Vault { own, ..vault(synced.path()) },
                Vault { own: true, writable: false, ..vault(xpipe.path()) },
            ];
            let container = json!({"name": "db", "state": "running", "image": "x", "project": "shop", "stack": ""});
            let live = serde_json::from_value(json!({ "containers": [container] })).unwrap();
            let live = HashMap::from([("ctx".to_string(), live)]);
            Catalog::new(Workspace::default(), vaults, "", HashMap::new(), live)
        };
        let (container, project) = ("ctx/container/db", "ctx/project/shop");
        let repository = Repository::parse("https://github.com/me/shop").unwrap();
        // A shared vault must not learn what is on this PC only.
        assert!(matches!(load(false).link(project, Some(&repository)), Err(EditError::ReadOnly)));
        assert!(load(false).is_linkable("Web"));
        load(true).link(project, Some(&repository)).unwrap();
        assert_eq!(load(true).repository(container), Some((&repository, Some("shop".into()))));
        assert_eq!(load(false).repository(container), None);
        let own = Repository::parse("git@gitlab.com:me/db.git").unwrap();
        load(true).link(container, Some(&own)).unwrap();
        assert_eq!(load(true).repository(container), Some((&own, None)));
        load(true).link(container, None).unwrap();
        load(true).link(project, None).unwrap();
        assert_eq!(load(true).repository(container), None);
    }

    #[test]
    fn gives_an_identity_to_the_instances_of_a_profile() {
        let (synced, xpipe) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(synced.path().join(".git")).unwrap();
        let identity = |user: &str| json!({"type": "syncedIdentity", "username": user});
        catalog_in(synced.path(), &[("a", identity("anna")), ("b", identity("bruno"))], "", Workspace::default());
        let stores = [
            ("aws", json!({"type": "awsProfile", "name": "work", "region": null, "sourceFromFile": true})),
            ("ec2", json!({"type": "awsEc2Group", "parent": "aws"})),
            ("saved", json!({"type": "awsEc2Instance", "parent": "ec2", "instanceId": "i-1", "useSsm": false})),
        ];
        catalog_in(xpipe.path(), &stores, "", Workspace::default());
        let load = |own: bool| {
            let mut vaults = vec![
                Vault { own, ..vault(synced.path()) },
                Vault { own: true, writable: false, ..vault(xpipe.path()) },
            ];
            let category = json!({"name": "C", "parentUuid": null, "config": {"defaultIdentityStore": "a"}});
            vaults[0].categories.insert("c".into(), serde_json::from_value(category).unwrap());
            vaults[1].entries.values_mut().for_each(|e| e.category = "c".into());
            let instance = |id: &str| json!({"id": id, "state": "running", "public_ip": "1.2.3.4"});
            let live = serde_json::from_value(json!({"instances": [instance("i-1"), instance("i-2")]})).unwrap();
            Catalog::new(Workspace::default(), vaults, "", HashMap::new(), HashMap::from([("aws".to_string(), live)]))
        };
        let users =
            |c: &Catalog| ["saved", "aws/instance/i-2"].map(|id| c.ssh_host(id, 0).unwrap().user.unwrap_or_default());
        assert_eq!(users(&load(true)), ["anna", "anna"], "from the category");
        load(true).set_group_identity("aws", Some("b")).unwrap();
        assert_eq!(
            (load(true).group_identity("aws"), users(&load(true))),
            (Some("b"), ["bruno", "bruno"].map(Into::into))
        );
        assert_eq!(users(&load(false)), ["ec2-user", "ec2-user"], "a vault of others decides nothing");
        assert!(matches!(load(false).set_group_identity("aws", Some("b")), Err(EditError::ReadOnly)));
        assert!(
            load(true).identities_for_group("saved").is_empty() && load(true).identities_for_group("aws").len() == 2
        );
        load(true).set_group_identity("aws", Some("gone")).unwrap();
        assert_eq!(users(&load(true)), ["anna", "anna"], "one that no longer exists");
        load(true).set_group_identity("aws", None).unwrap();
        assert_eq!(load(true).group_identity("aws"), None);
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
