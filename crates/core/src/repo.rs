//! The repository of the project behind a connection, and its clones on this PC.
//!
//! The link is in the vault, for every device. Where the clones are stays here.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    bridge,
    catalog::{Catalog, Item, Kind},
    edit::EditError,
    files::{Files, FilesError},
    hop::{Hop, Route},
    live,
    paths::{self, PathsError},
    process, ssh_config,
    terminal::{self, TerminalError},
};

/// Long enough to start a WSL distribution, or to ask a remote system.
const TIMEOUT: Duration = Duration::from_secs(45);
/// How far below a folder of projects to look for clones.
const DEPTH: usize = 3;
/// Where people keep their projects, inside the home, next to those that end with "projects".
const FOLDERS: [&str; 7] = ["source/repos", "repos", "src", "code", "dev", "git", "work"];

#[derive(Debug, thiserror::Error)]
pub enum RepoError {
    #[error("this is not the address of a repository on a server, such as https://github.com/owner/name")]
    Address,
    #[error("no repository is linked to this connection")]
    NotLinked,
    #[error("{0} is not inside a git repository")]
    NotARepository(String),
    #[error("the repository in {0} has no remote on a server")]
    NoRemote(String),
    #[error("the folder contains {found}, but the connection is linked to {linked}")]
    Different { linked: String, found: String },
    #[error("git did not finish the clone")]
    Clone,
    #[error("no answer in time")]
    Timeout,
    #[error("{0}")]
    Failed(String),
    #[error("cannot start {program}: {source}")]
    Start { program: String, source: std::io::Error },
    #[error("cannot read {}: {source}", path.display())]
    State { path: PathBuf, source: std::io::Error },
    #[error(transparent)]
    Edit(#[from] EditError),
    #[error(transparent)]
    Files(#[from] FilesError),
    #[error(transparent)]
    Paths(#[from] PathsError),
    #[error(transparent)]
    Terminal(#[from] TerminalError),
}

/// The address of a repository on a server. It never contains a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    url: String,
    host: String,
    /// Without `.git` at the end.
    path: String,
}

impl Repository {
    /// Accepts only what `git` reaches through HTTP or SSH: other forms can run programs.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let plain = |text: &str, more: &str| {
            !text.is_empty()
                && !text.starts_with('-')
                && text.chars().all(|c| c.is_ascii_alphanumeric() || more.contains(c))
        };
        let (scheme, authority, path) = match text.split_once("://") {
            Some((scheme @ ("https" | "http" | "ssh"), rest)) => {
                let (authority, path) = rest.split_once('/')?;
                (scheme, authority, path)
            }
            Some(_) => return None,
            None => match text.split_once(':') {
                Some((authority, path)) => ("", authority, path),
                // As copied from the address bar of a browser.
                None => text.split_once('/').map(|(host, path)| ("https", host, path))?,
            },
        };
        let (user, server) = authority.rsplit_once('@').map_or(("", authority), |(user, server)| (user, server));
        let user = user.split(':').next().unwrap_or_default();
        let (host, port) = server.split_once(':').unwrap_or((server, "0"));
        // One letter before a colon is a drive of this PC.
        if !plain(host, ".-_")
            || host.len() < 2
            || port.parse::<u16>().is_err()
            || !(user.is_empty() || plain(user, ".-_"))
        {
            return None;
        }
        let trimmed = path.trim_matches('/');
        let short = match trimmed.len().checked_sub(4).and_then(|end| trimmed.split_at_checked(end)) {
            Some((short, end)) if end.eq_ignore_ascii_case(".git") => short,
            _ => trimmed,
        };
        // As a folder, `.git` would make its parent a repository with the configuration of someone else.
        let is_reserved = |part: &str| ["", ".", "..", ".git", "git~1"].contains(&part.to_ascii_lowercase().as_str());
        // Without a scheme, what comes before an `@` here is a password.
        let allowed = if scheme.is_empty() { ".-_~+%" } else { ".-_~+%@" };
        if !short.split('/').all(|part| plain(part, allowed) && !is_reserved(part)) {
            return None;
        }
        let user = if user.is_empty() { String::new() } else { format!("{user}@") };
        let url = match scheme {
            "" => format!("{user}{host}:{path}"),
            "ssh" => format!("ssh://{user}{server}/{path}"),
            _ => format!("{scheme}://{server}/{path}"),
        };
        Some(Self { url, host: host.into(), path: short.into() })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// The same for every address of the repository.
    fn key(&self) -> String {
        format!("{}/{}", self.host, self.path).to_lowercase()
    }

    pub fn is_same(&self, other: &Self) -> bool {
        self.key() == other.key()
    }

    /// The page to open in a browser.
    pub fn page(&self) -> String {
        match self.url.split_once("://") {
            Some(("https" | "http", _)) => self.url.strip_suffix(".git").unwrap_or(&self.url).into(),
            _ => format!("https://{}/{}", self.host, self.path),
        }
    }

    /// The server and the path, such as `github.com/owner/name`: the same path can exist on any server.
    pub fn title(&self) -> String {
        format!("{}/{}", self.host, self.path)
    }

    /// The folder of a clone. It is never one of those, with a dot, where programs look for settings.
    fn name(&self) -> &str {
        let name = self.path.rsplit('/').next().unwrap_or(&self.path).trim_start_matches('.');
        if name.is_empty() { "repository" } else { name }
    }
}

/// The repositories that a vault links to its connections, by id.
pub fn links(vault: &Path) -> BTreeMap<String, Repository> {
    let file = std::fs::read(vault.join(LINKS)).ok();
    let links: BTreeMap<String, Value> = file.and_then(|f| serde_json::from_slice(&f).ok()).unwrap_or_default();
    links.into_iter().filter_map(|(id, link)| Some((id, Repository::parse(link.get("url")?.as_str()?)?))).collect()
}

/// The file of a vault that XPipe does not know, and leaves as it is.
pub const LINKS: &str = "shellgate/repositories.json";

/// A folder of this PC, or of one of its WSL distributions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub distribution: Option<String>,
    /// As its own system writes it.
    pub path: String,
}

impl Location {
    /// Recognizes the folders of WSL as Windows shows them.
    pub fn of(folder: &Path) -> Self {
        if cfg!(not(windows)) {
            return Self { distribution: None, path: folder.to_string_lossy().into_owned() };
        }
        let text = folder.to_string_lossy().replace('/', r"\");
        let share = text.strip_prefix(r"\\?\UNC\").or(text.strip_prefix(r"\\")).and_then(|t| t.split_once('\\'));
        if let Some((server, rest)) = share
            && ["wsl.localhost", "wsl$"].contains(&server.to_lowercase().as_str())
        {
            let (distribution, path) = rest.split_once('\\').unwrap_or((rest, ""));
            let path = format!("/{}", path.trim_end_matches('\\').replace('\\', "/"));
            return Self { distribution: Some(distribution.into()), path };
        }
        Self { distribution: None, path: text }
    }

    /// The folder as the programs of Windows see it.
    pub fn folder(&self) -> PathBuf {
        match &self.distribution {
            None => PathBuf::from(&self.path),
            Some(name) => PathBuf::from(format!(r"\\wsl.localhost\{name}{}", self.path.replace('/', r"\"))),
        }
    }

    /// The key of the folders of the same system in [`Local`].
    fn system(&self) -> &str {
        self.distribution.as_deref().unwrap_or_default()
    }

    fn in_system(system: &str, path: &str) -> Self {
        Self { distribution: (!system.is_empty()).then(|| system.into()), path: path.into() }
    }

    fn is_clone(&self) -> bool {
        self.folder().join(".git").exists()
    }

    fn command(&self, argv: &[&str]) -> Command {
        command(self.distribution.as_deref(), argv, false)
    }

    /// The output of a git command in this folder, or `None` if it failed.
    fn git(&self, arguments: &[&str]) -> Result<Option<String>, RepoError> {
        let argv = [&["git", "-C", &self.path], arguments].concat();
        output(&mut self.command(&argv))
    }

    /// The repository that contains this folder, and its remotes, `origin` first.
    fn inspect(&self) -> Result<(Self, Vec<Repository>), RepoError> {
        let shown = || self.folder().display().to_string();
        let root = self.git(&["rev-parse", "--show-toplevel"])?.ok_or_else(|| RepoError::NotARepository(shown()))?;
        let root = match self.distribution {
            Some(_) => root.trim_end().to_string(),
            None if cfg!(not(windows)) => root.trim_end().to_string(),
            None => root.trim_end().replace('/', r"\"),
        };
        let answer = self.git(&["config", "--get-regexp", REMOTES])?.unwrap_or_default();
        let mut remotes = remotes(&answer);
        remotes.sort_by_key(|(name, _)| *name != "remote.origin.url");
        let remotes: Vec<Repository> = remotes.into_iter().map(|(_, repository)| repository).collect();
        if remotes.is_empty() {
            return Err(RepoError::NoRemote(shown()));
        }
        Ok((Self { path: root, ..self.clone() }, remotes))
    }
}

const REMOTES: &str = r"^remote\..*\.url$";

/// Reads the answer of `git config --get-regexp`.
fn remotes(text: &str) -> Vec<(&str, Repository)> {
    text.lines()
        .filter_map(|line| {
            let (name, url) = line.split_once(' ')?;
            Some((name, Repository::parse(url)?))
        })
        .collect()
}

/// A command of this PC, or of a WSL distribution with its own programs.
fn command(distribution: Option<&str>, argv: &[&str], tty: bool) -> Command {
    let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
    let hop = distribution.map(|d| Hop::Wsl { distribution: d.into(), user: None });
    let argv = Route { hops: hop.into_iter().collect(), ..Default::default() }.run_command(&argv, tty);
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]).env("WSL_UTF8", "1");
    if let Some(distribution) = distribution {
        bridge::prepare(&mut command, distribution);
    }
    command
}

/// The output of a command, or `None` if it failed.
fn output(command: &mut Command) -> Result<Option<String>, RepoError> {
    let output = run(command)?;
    Ok(output.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned()))
}

fn run(command: &mut Command) -> Result<process::Output, RepoError> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = process::run(command, TIMEOUT).map_err(|source| RepoError::Start { program, source })?;
    if output.status.is_none() {
        return Err(RepoError::Timeout);
    }
    Ok(output)
}

/// The WSL distributions of this PC, without those that Docker Desktop keeps for itself.
pub fn distributions() -> Vec<String> {
    if cfg!(not(windows)) {
        return Vec::new();
    }
    let mut command = Command::new("wsl.exe");
    let list = output(command.args(["--list", "--quiet"]).env("WSL_UTF8", "1")).ok().flatten().unwrap_or_default();
    list.lines()
        .map(str::trim)
        .filter(|d| !d.is_empty() && !d.starts_with("docker-desktop"))
        .map(String::from)
        .collect()
}

/// What only this PC knows. The empty system is Windows, the others are WSL distributions.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Local {
    /// Folder of the clone, by key of the repository and by system.
    clones: BTreeMap<String, BTreeMap<String, String>>,
    /// The system chosen for a connection, by id.
    systems: BTreeMap<String, String>,
    /// Where the last clone was made, by system.
    folders: BTreeMap<String, String>,
    /// The last IDE, by key of the repository. The empty key is for any of them.
    ides: BTreeMap<String, String>,
}

impl Local {
    fn load() -> Result<Self, RepoError> {
        let path = paths::data_dir()?.join("clones.json");
        match std::fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).map_err(|e| RepoError::State { path, source: e.into() }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(RepoError::State { path, source }),
        }
    }

    /// The program and the window can change it at the same time.
    fn update(change: impl FnOnce(&mut Self)) -> Result<(), RepoError> {
        let dir = paths::data_dir()?;
        let path = dir.join("clones.lock");
        let lock = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::File::options().create(true).write(true).truncate(false).open(&path))
            .and_then(|file| file.lock().map(|()| file));
        let _lock = lock.map_err(|source| RepoError::State { path, source })?;
        let mut local = Self::load()?;
        change(&mut local);
        let text = serde_json::to_string_pretty(&local).expect("maps of texts serialize");
        Ok(paths::write_atomic(&dir.join("clones.json"), &text)?)
    }

    /// The known clones, those of the wanted system first.
    fn clones(&self, repository: &Repository, system: &str) -> Vec<Location> {
        let clones = self.clones.get(&repository.key()).into_iter().flatten();
        let mut clones: Vec<Location> = clones.map(|(system, path)| Location::in_system(system, path)).collect();
        clones.sort_by_key(|c| c.system() != system);
        clones
    }
}

/// A connection with its repository, on this PC.
#[derive(Debug, Clone)]
pub struct Project {
    pub id: String,
    pub repository: Repository,
    /// The system for the clone: a WSL distribution, or Windows when empty.
    system: String,
    pub ide: Option<String>,
}

impl Project {
    /// `distribution` is the choice for connections that have none of their own.
    pub fn of(catalog: &Catalog, id: &str, distribution: Option<&str>) -> Result<Self, RepoError> {
        let (repository, _) = catalog.repository(id).ok_or(RepoError::NotLinked)?;
        let mut local = Local::load()?;
        Ok(Self {
            system: local.systems.remove(id).or(distribution.map(String::from)).unwrap_or_default(),
            ide: local.ides.remove(&repository.key()).or_else(|| local.ides.remove("")),
            id: id.into(),
            repository: repository.clone(),
        })
    }

    pub fn distribution(&self) -> Option<&str> {
        (!self.system.is_empty()).then_some(&self.system)
    }

    /// The clone that Shellgate made or was told about.
    pub fn known(&self) -> Result<Option<Location>, RepoError> {
        Ok(Local::load()?.clones(&self.repository, &self.system).into_iter().find(Location::is_clone))
    }

    /// The clone that is already on this PC, even if Shellgate did not make it.
    pub fn find(&self) -> Result<Option<Location>, RepoError> {
        if let Some(known) = self.known()? {
            return Ok(Some(known));
        }
        let mut systems = vec![self.system.as_str()];
        if !self.system.is_empty() {
            systems.push("");
        }
        for system in systems {
            for folder in candidates(system, self.repository.name())? {
                let Ok((location, remotes)) = Location::in_system(system, &folder).inspect() else { continue };
                if remotes.iter().any(|r| r.is_same(&self.repository)) {
                    self.remember(&location)?;
                    return Ok(Some(location));
                }
            }
        }
        Ok(None)
    }

    fn remember(&self, location: &Location) -> Result<(), RepoError> {
        Local::update(|local| {
            let clones = local.clones.entry(self.repository.key()).or_default();
            clones.insert(location.system().into(), location.path.clone());
        })
    }

    /// The folder that receives the clone when the user chooses none.
    pub fn default_folder(&self) -> Result<Location, RepoError> {
        let known = Local::load()?.folders.remove(&self.system);
        let path = match known {
            Some(folder) => folder,
            None => roots(&self.system)?.into_iter().next().ok_or(PathsError::Missing("HOME"))?,
        };
        Ok(Location::in_system(&self.system, &path))
    }

    /// Clones the repository in the current terminal, unless there is already a clone.
    ///
    /// `folder` is where to create the folder of the clone.
    pub fn clone_here(&self, folder: Option<&Path>) -> Result<Location, RepoError> {
        let folder = match folder {
            Some(folder) => Location::of(folder),
            None => match self.find()? {
                Some(location) => return Ok(location),
                None => self.default_folder()?,
            },
        };
        let name = self.repository.name();
        let path = match folder.distribution {
            Some(_) => format!("{}/{name}", folder.path.trim_end_matches('/')),
            None => Files::local().place(&folder.path, name)?,
        };
        let target = Location { path, distribution: folder.distribution.clone() };
        let is_here = target.is_clone()
            && target.inspect().is_ok_and(|(_, remotes)| remotes.iter().any(|r| r.is_same(&self.repository)));
        if !is_here {
            let argv = ["git", "clone", "--", self.repository.url(), &target.path];
            let mut command = command(target.distribution.as_deref(), &argv, true);
            let program = command.get_program().to_string_lossy().into_owned();
            let status = command.status().map_err(|source| RepoError::Start { program, source })?;
            Some(status).filter(ExitStatus::success).ok_or(RepoError::Clone)?;
        }
        self.remember(&target)?;
        Local::update(|local| {
            local.systems.insert(self.id.clone(), target.system().into());
            local.folders.insert(folder.system().into(), folder.path.clone());
        })?;
        Ok(target)
    }

    pub fn remember_ide(&self, ide: &str) -> Result<(), RepoError> {
        Local::update(|local| {
            local.ides.extend([self.repository.key(), String::new()].map(|key| (key, ide.into())));
        })
    }
}

/// Uses an existing clone for a connection. Without a link, it creates one with the remote of the clone.
pub fn link_folder(catalog: &Catalog, id: &str, folder: &Path) -> Result<Location, RepoError> {
    let (location, remotes) = Location::of(folder).inspect()?;
    let repository = match catalog.repository(id) {
        Some((linked, _)) => remotes
            .iter()
            .find(|r| r.is_same(linked))
            .ok_or_else(|| RepoError::Different { linked: linked.url().into(), found: remotes[0].url().into() })?,
        None => {
            catalog.link(id, Some(&remotes[0]))?;
            &remotes[0]
        }
    };
    Local::update(|local| {
        let clones = local.clones.entry(repository.key()).or_default();
        clones.insert(location.system().into(), location.path.clone());
        local.systems.insert(id.into(), location.system().into());
    })?;
    Ok(location)
}

/// The folders of projects of a system, best first.
fn roots(system: &str) -> Result<Vec<String>, RepoError> {
    if !system.is_empty() {
        let list = FOLDERS.join(" ");
        let script = format!(
            r#"cd && for d in *[Pp]rojects {list}; do [ -d "$d" ] && printf '%s\n' "$PWD/$d"; done; printf '%s\n' "$PWD/projects""#
        );
        let found = output(&mut command(Some(system), &["sh", "-c", &script], false))?;
        let found = found.ok_or_else(|| RepoError::Failed(format!("WSL cannot list the folders of {system}")))?;
        let mut found: Vec<String> = found.lines().map(String::from).collect();
        found.dedup();
        return Ok(found);
    }
    let home = paths::home()?;
    let named = std::fs::read_dir(&home).into_iter().flatten().flatten().filter_map(|entry| {
        entry.file_name().to_string_lossy().to_lowercase().ends_with("projects").then(|| entry.path())
    });
    let mut found: Vec<PathBuf> =
        named.chain(FOLDERS.map(|f| home.join(f.replace('/', std::path::MAIN_SEPARATOR_STR)))).collect();
    found.retain(|f| f.is_dir());
    // A new clone goes next to the project created last.
    found.sort_by_cached_key(|f| std::cmp::Reverse(f.metadata().and_then(|m| m.modified()).ok()));
    if found.is_empty() {
        found.push(home.join("Projects"));
    }
    Ok(found.into_iter().map(|f| f.to_string_lossy().into_owned()).collect())
}

/// The clones whose configuration contains `name`.
fn candidates(system: &str, name: &str) -> Result<Vec<String>, RepoError> {
    let mut folders = roots(system)?;
    folders.extend(Local::load()?.folders.remove(system));
    folders.sort();
    folders.dedup();
    if !system.is_empty() {
        let depth = (DEPTH + 1).to_string();
        let script = r#"n=$1; m=$2; shift 2; for d; do [ -d "$d" ] && find "$d" -maxdepth "$m" \( -name node_modules -o -name '.?*' ! -name .git \) -prune -o -name .git -type d -print; done 2>/dev/null | while IFS= read -r g; do grep -qiF -e "$n" "$g/config" 2>/dev/null && printf '%s\n' "${g%/.git}"; done; true"#;
        let mut argv = vec!["sh", "-c", script, "sh", name, &depth];
        argv.extend(folders.iter().map(String::as_str));
        let found = output(&mut command(Some(system), &argv, false))?.unwrap_or_default();
        return Ok(found.lines().map(String::from).collect());
    }
    let mut found = Vec::new();
    folders.iter().for_each(|f| search(Path::new(f), DEPTH, &name.to_lowercase(), &mut found));
    Ok(found)
}

fn search(dir: &Path, depth: usize, name: &str, found: &mut Vec<String>) {
    if let Ok(config) = std::fs::read(dir.join(".git").join("config")) {
        if String::from_utf8_lossy(&config).to_lowercase().contains(name) {
            found.push(dir.to_string_lossy().into_owned());
        }
        return;
    }
    if depth == 0 {
        return;
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let skipped = |n: &OsStr| n == "node_modules" || n.to_string_lossy().starts_with('.');
        // A junction is not a directory here, so it cannot make a cycle.
        if entry.file_type().is_ok_and(|t| t.is_dir()) && !skipped(&entry.file_name()) {
            search(&entry.path(), depth - 1, name, found);
        }
    }
}

/// A repository that a container says it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub repository: Repository,
    /// The commit that is running.
    pub revision: Option<String>,
    /// The folder on this PC that Compose used.
    pub folder: Option<PathBuf>,
}

/// Whether [`origins`] can find something.
pub fn has_origins(item: &Item) -> bool {
    matches!(item.kind, Kind::Container | Kind::Service)
}

/// Where a container comes from, best guess first: its Compose folder, its labels, its image.
pub fn origins(catalog: &Catalog, id: &str) -> Result<Vec<Origin>, RepoError> {
    let Some((route, context, name)) = catalog.container_hop(id) else { return Ok(Vec::new()) };
    let ask = |argv: &[&str]| {
        let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
        run(&mut terminal::background(catalog, &route, &argv)?)
    };
    let format = r#"{"image":{{json .Config.Image}},"labels":{{json .Config.Labels}}}"#;
    let answer = ask(&["docker", "--context", &context, "inspect", "--type", "container", "--format", format, &name])?;
    if !answer.success() {
        return Err(RepoError::Failed(live::reason(&answer.stderr)));
    }
    let answer: Value = serde_json::from_slice(&answer.stdout).map_err(|e| RepoError::Failed(e.to_string()))?;
    let label = |name: &str| answer["labels"][name].as_str().filter(|v| !v.is_empty());
    let mut found: Vec<Origin> = Vec::new();
    match label("com.docker.compose.project.working_dir") {
        Some(dir) if route.hops.is_empty() => {
            // Docker Desktop does not tell the distribution that started the project.
            let places = compose_places(dir, &distributions());
            if let Some((location, remotes)) = places.iter().find_map(|p| p.inspect().ok()) {
                let revision = location.git(&["rev-parse", "HEAD"])?.and_then(|r| revision(&r));
                found.push(Origin { repository: remotes[0].clone(), revision, folder: Some(location.folder()) });
            }
        }
        Some(dir) if dir.starts_with('/') => {
            // It often belongs to another user. These commands run nothing of the repository.
            let script = r#"g() { git -c safe.directory='*' -C "$0" "$@"; }; g config --get remote.origin.url && g rev-parse HEAD"#;
            let answer = ask(&["sh", "-c", script, dir])?;
            let answer = String::from_utf8_lossy(&answer.stdout);
            let mut lines = answer.lines();
            if let Some(repository) = lines.next().and_then(Repository::parse) {
                found.push(Origin { repository, revision: lines.next().and_then(revision), folder: None });
            }
        }
        _ => {}
    }
    let source = ["org.opencontainers.image.source", "org.label-schema.vcs-url"].into_iter().find_map(label);
    let labelled = source.and_then(Repository::parse).map(|repository| {
        let labels = ["org.opencontainers.image.revision", "org.label-schema.vcs-ref"];
        Origin { repository, revision: labels.into_iter().find_map(label).and_then(revision), folder: None }
    });
    let from_image = || Some(Origin { repository: registry(answer["image"].as_str()?)?, revision: None, folder: None });
    if let Some(origin) = labelled.or_else(from_image)
        && !found.iter().any(|f| f.repository.is_same(&origin.repository))
    {
        found.push(origin);
    }
    Ok(found)
}

/// Where the folder of a Compose project can be on this PC.
///
/// The text is a label, which an image can set too: opening a folder of the
/// network would send the credentials of the user to its server.
fn compose_places(dir: &str, distributions: &[String]) -> Vec<Location> {
    if cfg!(not(windows)) {
        let is_own = dir.starts_with('/') && ssh_config::is_local_file(dir);
        return if is_own { vec![Location::of(Path::new(dir))] } else { Vec::new() };
    }
    if dir.starts_with('/') {
        return distributions.iter().map(|d| Location::in_system(d, dir)).collect();
    }
    let is_drive = matches!(dir.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic());
    let location = Location::of(Path::new(dir));
    let is_known = location.distribution.as_ref().is_some_and(|d| distributions.contains(d));
    if is_drive || is_known { vec![location] } else { Vec::new() }
}

/// The registries of GitHub and GitLab name an image after its repository.
fn registry(image: &str) -> Option<Repository> {
    let (server, path) = image.split_once('/')?;
    let host =
        [("ghcr.io", "github.com"), ("registry.gitlab.com", "gitlab.com")].into_iter().find(|(r, _)| *r == server)?.1;
    let path = path.split(['@', ':']).next()?;
    let mut parts = path.split('/');
    Repository::parse(&format!("https://{host}/{}/{}", parts.next()?, parts.next()?))
}

fn revision(text: &str) -> Option<String> {
    let text = text.trim();
    ((7..=64).contains(&text.len()) && text.chars().all(|c| c.is_ascii_hexdigit())).then(|| text.into())
}

/// How a clone differs from the commit that is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difference {
    /// The clone does not have that commit yet.
    Unknown,
    Commits {
        /// Running, and not in the clone.
        only_running: usize,
        /// In the clone, and not running.
        only_local: usize,
    },
}

pub fn compare(clone: &Location, revision: &str) -> Result<Difference, RepoError> {
    let range = format!("{revision}...HEAD");
    let answer = clone.git(&["rev-list", "--left-right", "--count", &range, "--"])?.unwrap_or_default();
    let mut counts = answer.split_whitespace().map(str::parse);
    Ok(match (counts.next(), counts.next()) {
        (Some(Ok(only_running)), Some(Ok(only_local))) => Difference::Commits { only_running, only_local },
        _ => Difference::Unknown,
    })
}

/// The link as the vault keeps it.
pub fn link_value(repository: &Repository) -> Value {
    json!({ "url": repository.url() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_servers() {
        let key = |text: &str| Repository::parse(text).map(|r| r.key());
        for same in [
            "https://github.com/Owner/name",
            "https://user:secret@github.com/owner/name.git",
            "git@github.com:owner/name.git",
            "ssh://git@github.com:22/owner/name.git",
            "github.com/owner/name/",
        ] {
            assert_eq!(key(same).as_deref(), Some("github.com/owner/name"), "{same}");
        }
        for bad in [
            "ext::sh -c calc",
            "file:///etc",
            "-uhttps://x.y/a",
            r"C:\a\b",
            "C:/a/b",
            "/etc/x",
            "https://-x/a",
            "https://x.y/../a",
            "https://x.y/a b",
            "https://x.y/",
            "git@-oProxyCommand=x:a/b",
            "https://x.y/a\nb",
            "-x@host.y:a/b",
            "host.y:-a",
            "https://x.y/a/.git.git",
            "https://x.y/a/.GIT",
            "https://x.y/a/.git/b",
            "https://x.y/a/git~1",
            "user:secret@github.com/owner/name",
        ] {
            assert_eq!(key(bad), None, "{bad}");
        }
        let parsed = Repository::parse("https://user:secret@gitlab.example.com:8443/a/b/c.git").unwrap();
        assert_eq!(parsed.url(), "https://gitlab.example.com:8443/a/b/c.git");
        assert_eq!(parsed.page(), "https://gitlab.example.com:8443/a/b/c");
        assert_eq!(Repository::parse("git@github.com:a/b.git").unwrap().page(), "https://github.com/a/b");
        assert_eq!(registry("ghcr.io/a/b/web:1@sha256:x").unwrap().key(), "github.com/a/b");
        assert_eq!(registry("redis:alpine"), None);
        let name = |text: &str| Repository::parse(text).unwrap().name().to_string();
        assert_eq!((name("github.com/a/.vscode"), name("github.com/a/B.GIT")), ("vscode".into(), "B".into()));
    }

    #[cfg(windows)]
    #[test]
    fn recognizes_wsl_folders() {
        for text in
            [r"\\wsl.localhost\NixOS\home\me\app", r"\\wsl$\NixOS\home\me\app\", "//wsl.localhost/NixOS/home/me/app"]
        {
            let location = Location::of(Path::new(text));
            assert_eq!((location.system(), location.path.as_str()), ("NixOS", "/home/me/app"));
            assert_eq!(location.folder(), Path::new(r"\\wsl.localhost\NixOS\home\me\app"));
        }
        assert_eq!(Location::of(Path::new(r"\\server\share")).distribution, None);
    }

    #[cfg(not(windows))]
    #[test]
    fn opens_no_network_folder_of_a_label() {
        for bad in ["//evil/s", "/net/evil/s", "/Network/evil", "/a/../net/evil", "~/app", "C:/app", "x", ""] {
            assert_eq!(compose_places(bad, &[]), [], "{bad}");
        }
        assert_eq!(compose_places("/Users/me/my app", &[])[0].folder(), Path::new("/Users/me/my app"));
    }

    #[cfg(windows)]
    #[test]
    fn opens_no_network_folder_of_a_label() {
        let places = |dir: &str| compose_places(dir, &["NixOS".to_string()]);
        for bad in
            [r"\\evil.example\s", r"\\?\UNC\evil\s", r"\\.\pipe\x", r"\\wsl.localhost\other\x", r"\evil", "x", "C:x"]
        {
            assert_eq!(places(bad), [], "{bad}");
        }
        assert_eq!(places(r"C:\app").len(), 1);
        for wsl in ["/home/me/app", r"\\wsl.localhost\NixOS\home\me\app"] {
            assert_eq!(places(wsl), [Location::in_system("NixOS", "/home/me/app")]);
        }
        // It stays inside the distribution.
        assert_eq!(places("//evil/s")[0].system(), "NixOS");
    }

    #[test]
    fn finds_and_compares_a_clone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("group").join("app");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let here = Location::of(&root);
        let git = |arguments: &[&str]| here.git(arguments).unwrap().expect("git works").trim().to_string();
        git(&["init", "-q"]);
        assert!(matches!(here.inspect(), Err(RepoError::NoRemote(_))));
        git(&["remote", "add", "fork", "https://example.com/me/app"]);
        git(&["remote", "add", "origin", "git@example.com:team/app.git"]);
        let commit = |message: &str| {
            let user = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            git(&[&user[..], &["commit", "-q", "--allow-empty", "-m", message]].concat());
            git(&["rev-parse", "HEAD"])
        };
        let first = commit("one");
        let second = commit("two");
        let (location, remotes) = Location::of(&root.join("sub")).inspect().unwrap();
        assert!(location.is_clone() && Path::new(&location.path).ends_with("group/app"));
        assert_eq!(remotes[0].key(), "example.com/team/app");
        let mut found = Vec::new();
        search(dir.path(), DEPTH, "team/app", &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!(compare(&here, &first).unwrap(), Difference::Commits { only_running: 0, only_local: 1 });
        assert_eq!(compare(&here, &second).unwrap(), Difference::Commits { only_running: 0, only_local: 0 });
        assert_eq!(compare(&here, &"0".repeat(40)).unwrap(), Difference::Unknown);
        assert!(matches!(Location::of(dir.path()).inspect(), Err(RepoError::NotARepository(_))));
    }
}
