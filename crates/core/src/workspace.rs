//! Which vaults to read, and the settings that stay on this PC.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    edit::{self, EditError},
    logo::Logos,
    opener::Terminal,
    paths::{self, PathsError},
    ssh_config,
    sync::{is_repository, remote_url},
    team::{Mapped, Publication, SharedPassword},
    vault,
};

/// Name of the workspace that exists without any configuration.
const DEFAULT: &str = "XPipe";

#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    #[error(transparent)]
    Paths(#[from] PathsError),
    #[error("cannot read {}: {source}", path.display())]
    Read { path: PathBuf, source: std::io::Error },
    #[error("{} is malformed: {source}", path.display())]
    Malformed { path: PathBuf, source: serde_json::Error },
    #[error("there is no workspace called \"{0}\"")]
    Unknown(String),
    #[error("there is already a workspace called \"{0}\"")]
    Exists(String),
    #[error("cannot create the vault: {0}")]
    Create(#[from] EditError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub active: String,
    pub workspaces: Vec<Workspace>,
    pub mica_alt: bool,
    /// Whether to measure the systems reached over SSH and WSL without being asked. See [`crate::Meter`].
    pub auto_metrics: bool,
    /// Whether the app asks again, without being told, the sources that the user has already asked once.
    pub auto_refresh: bool,
    /// Whether the app keeps its terminals in its own window.
    pub dock_terminal: bool,
    pub terminal: Terminal,
    /// The command of [`Terminal::Custom`], with `$CMD` where the script to run goes.
    pub terminal_command: String,
    pub language: Language,
    /// The name of one of [`crate::editors`]; `None` is the first.
    pub editor: Option<String>,
    /// The WSL distribution where projects are cloned; `None` is Windows.
    pub distribution: Option<String>,
    /// The socket of the SSH agent in each WSL distribution that has it. See [`crate::bridge_agent`].
    pub bridges: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "en")]
    English,
    #[serde(rename = "it")]
    Italian,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Workspace {
    pub name: String,
    /// Clones of vault repositories, the only places Shellgate writes to.
    pub vaults: Vec<PathBuf>,
    /// Also show the entries that the local XPipe does not synchronize.
    pub xpipe: bool,
    /// Pipe of the SSH agent, or its socket on macOS; `None` is the one `ssh` uses by itself.
    pub agent: Option<String>,
    /// Agents of single identities, by id.
    pub agents: BTreeMap<String, String>,
    /// `op://` references or `keyring`, by identity id.
    pub passwords: BTreeMap<String, String>,
    /// The systems, as [`crate::Catalog::password_targets`] gives them, that may receive each of those passwords.
    pub password_targets: BTreeMap<String, Vec<String>>,
    /// What the identities of the teams are on this PC, by id.
    pub identities: BTreeMap<String, Mapped>,
    /// Whether agents see the connections the user said nothing about. See [`crate::Catalog::agent_connections`].
    pub agents_see_all: bool,
    /// Who gives the logos of the sites that the systems serve.
    pub logos: Logos,
    /// A vault given on the command line, read-only.
    #[serde(skip)]
    pub only: Option<PathBuf>,
}

pub struct Source {
    pub dir: PathBuf,
    pub writable: bool,
    /// A vault of the user alone: the local XPipe and the clone of its repository.
    /// The entries of one may refer to the entries of the other.
    pub own: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let workspace = Workspace { name: DEFAULT.into(), xpipe: true, ..Default::default() };
        Self {
            active: DEFAULT.into(),
            workspaces: vec![workspace],
            mica_alt: false,
            auto_metrics: true,
            auto_refresh: true,
            dock_terminal: true,
            terminal: Terminal::default(),
            terminal_command: String::new(),
            language: Language::default(),
            editor: None,
            distribution: None,
            bridges: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn load() -> Result<Self, WorkspaceError> {
        paths::protect()?;
        let path = file()?;
        match std::fs::read(&path) {
            Ok(text) => {
                let settings: Self =
                    serde_json::from_slice(&text).map_err(|source| WorkspaceError::Malformed { path, source })?;
                Ok(if settings.workspaces.is_empty() { Self::default() } else { settings })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(WorkspaceError::Read { path, source }),
        }
    }

    pub fn save(&self) -> Result<(), WorkspaceError> {
        let text = serde_json::to_string_pretty(self).expect("settings serialize");
        Ok(paths::write_atomic(&file()?, &text)?)
    }

    pub fn active(&self) -> &Workspace {
        self.workspaces.iter().find(|w| w.name == self.active).unwrap_or(&self.workspaces[0])
    }

    pub fn active_mut(&mut self) -> &mut Workspace {
        let index = self.workspaces.iter().position(|w| w.name == self.active).unwrap_or(0);
        &mut self.workspaces[index]
    }

    /// Adds a clone to the workspace `name`, made if needed, and activates it.
    pub fn add_vault(&mut self, name: &str, dir: PathBuf, xpipe: bool) {
        let index = self.workspaces.iter().position(|w| w.name.eq_ignore_ascii_case(name)).unwrap_or_else(|| {
            self.workspaces.push(Workspace { name: name.into(), ..Default::default() });
            self.workspaces.len() - 1
        });
        let workspace = &mut self.workspaces[index];
        workspace.xpipe |= xpipe;
        if !workspace.vaults.contains(&dir) {
            workspace.vaults.push(dir);
        }
        self.active = workspace.name.clone();
    }

    /// Adds a workspace with a new vault, empty and only on this PC, and activates it.
    pub fn create_vault(&mut self, name: &str) -> Result<(), WorkspaceError> {
        if !edit::is_line(name) {
            return Err(EditError::Invalid("name").into());
        }
        if self.workspaces.iter().any(|w| w.name.eq_ignore_ascii_case(name)) {
            return Err(WorkspaceError::Exists(name.into()));
        }
        // Never the folder of another one, even if its workspace is gone.
        let dir = self.clone_dir(&format!("{}/{name}", uuid::Uuid::new_v4()))?;
        vault::create(&dir)?;
        self.add_vault(name, dir, false);
        Ok(())
    }

    /// The folder for a new clone, or the one that already holds this repository.
    pub fn clone_dir(&self, remote: &str) -> Result<PathBuf, PathsError> {
        let name = remote.trim_end_matches(['/', '\\']).rsplit(['/', '\\', ':']).next().unwrap_or_default();
        let slug = ssh_config::slug(name.trim_end_matches(".git"));
        let slug = slug.strip_prefix("sg-").unwrap_or(&slug);
        Ok(paths::local_dir()?.join("vaults").join(format!("{slug}-{:08x}", fnv(remote))))
    }
}

/// Two repositories may have the same name; the hash keeps their clones apart.
fn fnv(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

fn file() -> Result<PathBuf, PathsError> {
    Ok(paths::data_dir()?.join("settings.json"))
}

impl Workspace {
    /// The vault or workspace named by the caller, `SHELLGATE_VAULT`, or the active workspace.
    pub fn choose(vault: Option<PathBuf>, name: Option<&str>) -> Result<Self, WorkspaceError> {
        paths::protect()?;
        if let Some(name) = name {
            let settings = Settings::load()?;
            let found = settings.workspaces.into_iter().find(|w| w.name.eq_ignore_ascii_case(name));
            return found.ok_or_else(|| WorkspaceError::Unknown(name.into()));
        }
        match vault.or_else(|| std::env::var_os("SHELLGATE_VAULT").map(PathBuf::from)) {
            Some(dir) => Ok(Self { name: dir.to_string_lossy().into_owned(), only: Some(dir), ..Default::default() }),
            None => Ok(Settings::load()?.active().clone()),
        }
    }

    /// Whether the user has still to say which vault to use: at the first start, or when there is none to read.
    pub fn needs_vault(&self) -> Result<bool, PathsError> {
        let is_chosen = self.only.is_some() || !self.vaults.is_empty();
        Ok(!is_chosen && !(self.xpipe && file()?.exists() && has_xpipe()))
    }

    /// The vault that is only on this PC, which [`crate::connect`] can put in a repository.
    pub fn local_vault(&self) -> Option<&PathBuf> {
        self.vaults.iter().find(|dir| !is_repository(dir) && vault::version(dir).is_some())
    }

    /// Uses the identities of who publishes for the ones that the team will see.
    pub fn map(&mut self, publication: &Publication) {
        for (id, mapped) in &publication.mapped {
            self.identities.entry(id.clone()).or_insert_with(|| mapped.clone());
        }
    }

    /// Uses the password that a team shares, for the systems that the user has seen in `shared`.
    pub fn approve(&mut self, identity: &str, shared: &SharedPassword) {
        self.passwords.insert(identity.into(), shared.reference.clone());
        self.password_targets.insert(identity.into(), shared.targets.clone());
    }

    /// Asks for the password of an identity again.
    pub fn forget_password(&mut self, identity: &str) {
        self.passwords.remove(identity);
        self.password_targets.remove(identity);
    }

    /// The arguments that select this workspace in another `shellgate`.
    pub fn args(&self) -> [String; 2] {
        match &self.only {
            Some(dir) => ["--vault".into(), dir.to_string_lossy().into_owned()],
            None => ["--workspace".into(), self.name.clone()],
        }
    }

    /// Where to read from. The first source that has an entry wins.
    pub fn sources(&self) -> Result<Vec<Source>, PathsError> {
        if let Some(dir) = &self.only {
            return Ok(vec![Source { dir: dir.clone(), writable: false, own: true }]);
        }
        let xpipe = if self.xpipe && !self.vaults.is_empty() { remote_url(&xpipe_dir()?) } else { None };
        let own = |dir: &Path| xpipe.is_some() && remote_url(dir) == xpipe;
        let mut sources: Vec<Source> =
            self.vaults.iter().map(|dir| Source { dir: dir.clone(), writable: true, own: own(dir) }).collect();
        if self.xpipe {
            sources.push(Source { dir: xpipe_dir()?, writable: false, own: true });
        }
        Ok(sources)
    }

    /// The folder of the files generated for this workspace.
    pub fn state_dir(&self) -> Result<PathBuf, PathsError> {
        Ok(paths::data_dir()?.join("workspaces").join(format!("{:08x}", fnv(&self.name))))
    }

    /// The last answers of Docker, Kubernetes and AWS.
    pub fn live_dir(&self) -> Result<PathBuf, PathsError> {
        Ok(paths::cache_dir()?.join("live").join(format!("{:08x}", fnv(&self.name))))
    }
}

pub fn xpipe_dir() -> Result<PathBuf, PathsError> {
    Ok(paths::home()?.join(".xpipe").join("storage"))
}

/// Whether XPipe has a vault on this PC.
pub fn has_xpipe() -> bool {
    xpipe_dir().is_ok_and(|dir| vault::version(&dir).is_some())
}

/// The SSH agents that are listening now, without the one that `ssh` uses by itself (`SSH_AUTH_SOCK`): macOS gives it
/// another path at every start.
#[cfg(not(windows))]
pub fn running_agents() -> Vec<String> {
    let one_password = "Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock";
    let socket = paths::home().ok().map(|home| home.join(one_password)).filter(|socket| socket.exists());
    socket.map(|socket| socket.to_string_lossy().into_owned()).into_iter().collect()
}

/// The SSH agents that are listening now, as pipes.
#[cfg(windows)]
pub fn running_agents() -> Vec<String> {
    let Ok(pipes) = std::fs::read_dir(Path::new(r"\\.\pipe\")) else { return Vec::new() };
    let mut found: Vec<String> = pipes
        .filter_map(|p| p.ok()?.file_name().into_string().ok())
        .filter(|n| n.contains("ssh-agent") || n.starts_with("pageant"))
        .map(|n| format!(r"\\.\pipe\{n}"))
        .filter(|p| ssh_config::is_pipe(p))
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_settings_and_separates_clones() {
        let settings: Settings =
            serde_json::from_str(r#"{"active":"Lavoro","workspaces":[{"name":"Lavoro"}]}"#).unwrap();
        assert_eq!((settings.active().name.as_str(), settings.active().xpipe), ("Lavoro", false));
        let dir = |remote: &str| settings.clone_dir(remote).unwrap();
        assert_ne!(dir("git@a:x/vault.git"), dir("git@b:x/vault.git"));
        assert!(dir("git@a:x/vault.git").file_name().unwrap().to_str().unwrap().starts_with("vault-"));
    }

    #[test]
    fn a_workspace_without_a_vault_asks_for_one() {
        let is_asked = |w: Workspace| w.needs_vault().unwrap();
        assert!(is_asked(Workspace::default()));
        assert!(!is_asked(Workspace { only: Some("vault".into()), ..Default::default() }));
        assert!(!is_asked(Workspace { vaults: vec!["vault".into()], xpipe: true, ..Default::default() }));
        assert!(matches!(Settings::default().create_vault("xpipe"), Err(WorkspaceError::Exists(_))));
    }
}
