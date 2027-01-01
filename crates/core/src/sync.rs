//! Two-way synchronization of a vault clone, through the user's own `git`.

use std::{
    collections::HashSet,
    fs::File,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

use serde_json::{Map, Value};

use crate::{
    catalog::{now, rfc3339},
    crypto::is_encrypted,
    json,
    paths::{self, PathsError},
    process, team, vault,
};

const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);
/// Long enough to unlock 1Password, short enough to notice that it never answers.
const NETWORK_TIMEOUT: Duration = Duration::from_secs(90);
const ATTEMPTS: u32 = 3;
/// Leaves files changed on both sides to `merge`, which knows about fields.
const ATTRIBUTES: &str = "*.json -merge\n";
const MESSAGE: &str = "Update connections with Shellgate";

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("cannot start git: {0}")]
    Start(std::io::Error),
    #[error("git {step} did not finish within {} s: is the SSH agent locked?", NETWORK_TIMEOUT.as_secs())]
    Timeout { step: String },
    #[error("git {step} failed: {message}")]
    Git { step: String, message: String },
    #[error("cannot lock the vault: {0}")]
    Lock(std::io::Error),
    #[error("this repository does not contain an XPipe vault")]
    NotAVault,
    #[error("the vault has format {0}, which this version cannot write")]
    UnsupportedVersion(String),
    #[error("{0} was changed on both sides and cannot be merged")]
    Unmergeable(String),
    #[error("nothing was sent to the team: \"{name}\" contains {what}")]
    Secret { name: String, what: &'static str },
    #[error("this repository already contains a vault: add it as it is")]
    AlreadyAVault,
    #[error("this repository is not empty: a vault can only go in a new one")]
    NotEmpty,
    #[error(transparent)]
    Paths(#[from] PathsError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Local,
    Remote,
}

/// A field with different new values on the two sides.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub file: String,
    /// Name of the connection.
    pub name: String,
    pub field: String,
    pub local: Option<Value>,
    pub remote: Option<Value>,
}

impl Conflict {
    /// The two values as text, or `None` for encrypted ones.
    pub fn shown(value: Option<&Value>) -> Option<String> {
        match value {
            None | Some(Value::Null) => Some(String::new()),
            Some(Value::String(s)) => Some(s.clone()),
            Some(v) if v.to_string().contains("\"secrets\"") => None,
            // Such as the image of an icon.
            Some(v) => Some(v.to_string().chars().take(200).collect()),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Synced { received: bool, sent: bool },
    Conflicts(Vec<Conflict>),
}

/// Exclusive access to the files of a clone, across all Shellgate processes.
pub struct Lock(#[expect(dead_code, reason = "closing the file releases the lock")] File);

impl Lock {
    pub fn acquire(dir: &Path) -> Result<Self, std::io::Error> {
        // Without a repository it goes next to the vault, or it would end up in the first commit.
        let path =
            if is_repository(dir) { dir.join(".git").join("shellgate.lock") } else { dir.with_extension("lock") };
        let file = File::options().create(true).write(true).truncate(false).open(path)?;
        file.lock()?;
        Ok(Self(file))
    }
}

/// Whether a vault has a repository of its own. Git alone would also find one in the folders above.
pub fn is_repository(dir: &Path) -> bool {
    dir.join(".git").exists()
}

struct Repo<'a>(&'a Path);

impl Repo<'_> {
    fn run(&self, args: &[&str], timeout: Duration) -> Result<process::Output, SyncError> {
        let mut command = Command::new("git");
        command.arg("-C").arg(self.0).args(args).env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C");
        // Nobody can answer: without this `ssh` would stop at the terminal until the time limit.
        #[cfg(not(windows))]
        command.env("SSH_ASKPASS", "/usr/bin/false").env("SSH_ASKPASS_REQUIRE", "force");
        // The user may sign the commits with a key that asks for an approval.
        #[cfg(test)]
        command.envs([
            ("GIT_CONFIG_COUNT", "3"),
            ("GIT_CONFIG_KEY_0", "commit.gpgsign"),
            ("GIT_CONFIG_VALUE_0", "false"),
            ("GIT_CONFIG_KEY_1", "user.name"),
            ("GIT_CONFIG_VALUE_1", "t"),
            ("GIT_CONFIG_KEY_2", "user.email"),
            ("GIT_CONFIG_VALUE_2", "t@example.com"),
        ]);
        let output = process::run(&mut command, timeout).map_err(SyncError::Start)?;
        if output.status.is_none() {
            return Err(SyncError::Timeout { step: args[0].into() });
        }
        Ok(output)
    }

    fn git(&self, args: &[&str]) -> Result<String, SyncError> {
        self.git_within(args, LOCAL_TIMEOUT)
    }

    fn git_within(&self, args: &[&str], timeout: Duration) -> Result<String, SyncError> {
        let output = self.run(args, timeout)?;
        if !output.success() {
            return Err(SyncError::Git { step: args[0].into(), message: last_lines(&output.stderr) });
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn test(&self, args: &[&str]) -> Result<bool, SyncError> {
        Ok(self.run(args, LOCAL_TIMEOUT)?.success())
    }

    fn commit_local(&self) -> Result<(), SyncError> {
        self.git(&["add", "-A", "--", "."])?;
        if !self.test(&["diff", "--cached", "--quiet"])? {
            self.git_within(&["commit", "-q", "-m", MESSAGE], NETWORK_TIMEOUT)?;
        }
        Ok(())
    }

    /// Refuses to send to a team what must stay on this PC. See [`team::problem`].
    fn check(&self, files: &str) -> Result<(), SyncError> {
        for file in files.split('\0').filter(|f| !f.is_empty()) {
            if let Some(what) = team::problem(self.0, file) {
                return Err(SyncError::Secret { name: self.name_here(file), what });
            }
        }
        Ok(())
    }

    /// Checks every version of every file that a push would send, also in the commits made by hand.
    fn check_outgoing(&self, upstream: &str) -> Result<(), SyncError> {
        for commit in self.git(&["rev-list", &format!("{upstream}..HEAD")])?.lines() {
            // Of a merge, only what is in neither side: the rest is in its own commit.
            let list =
                ["diff-tree", "-r", "-c", "--root", "--no-commit-id", "--name-only", "--no-renames", "-z", commit];
            for file in self.git(&list)?.split('\0').filter(|f| !f.is_empty()) {
                let is_deleted = self.git(&["--literal-pathspecs", "ls-tree", "-z", commit, "--", file])?.is_empty();
                let output = self.run(&["show", &format!("{commit}:{file}")], LOCAL_TIMEOUT)?;
                if !is_deleted && !output.success() {
                    return Err(SyncError::Git { step: "show".into(), message: last_lines(&output.stderr) });
                }
                let content = (!is_deleted).then_some(&output.stdout[..]);
                if let Some(what) = team::problem_in(self.0, file, content) {
                    return Err(SyncError::Secret { name: format!("{file}, commit {}", &commit[..8]), what });
                }
            }
        }
        Ok(())
    }

    fn json(&self, stage: u8, path: &str) -> Result<Option<Value>, SyncError> {
        let output = self.run(&["show", &format!(":{stage}:{path}")], LOCAL_TIMEOUT)?;
        Ok(output.success().then(|| serde_json::from_slice(&output.stdout).ok()).flatten())
    }

    /// Joins the two histories. Changes nothing when it returns conflicts.
    fn merge(&self, upstream: &str, choices: &[(Conflict, Side)]) -> Result<Vec<Conflict>, SyncError> {
        let merged = self.run(&["merge", "--no-commit", "--no-ff", upstream], LOCAL_TIMEOUT)?;
        let result = self.resolve(choices).and_then(|conflicts| {
            if !conflicts.is_empty() {
                return Ok(conflicts);
            }
            if !self.0.join(".git").join("MERGE_HEAD").exists() {
                return Err(SyncError::Git { step: "merge".into(), message: last_lines(&merged.stderr) });
            }
            self.git_within(&["commit", "-q", "--no-edit"], NETWORK_TIMEOUT)?;
            Ok(conflicts)
        });
        if !matches!(&result, Ok(c) if c.is_empty()) {
            // Fails when the merge did not even start; the first error matters more.
            self.run(&["merge", "--abort"], LOCAL_TIMEOUT)?;
        }
        result
    }

    fn resolve(&self, choices: &[(Conflict, Side)]) -> Result<Vec<Conflict>, SyncError> {
        let mut conflicts = Vec::new();
        for (path, stages) in unmerged(&self.git(&["ls-files", "-u", "-z"])?) {
            match (stages[1], stages[2]) {
                // Deleted on one side, changed on the other: nobody loses a change.
                (true, false) => self.restore("HEAD", &path)?,
                (false, true) => self.restore("MERGE_HEAD", &path)?,
                _ if path == "README.md" => {
                    self.git(&["checkout", "--theirs", "--", &path])?;
                    self.git(&["add", "--", &path])?;
                }
                _ if path.ends_with(".json") => conflicts.extend(self.resolve_json(&path, choices)?),
                _ if path.ends_with("notes.md") => {
                    conflicts.extend(self.resolve_text(&path, choices)?);
                }
                _ => return Err(SyncError::Unmergeable(path)),
            }
        }
        Ok(conflicts)
    }

    /// Brings back the whole entry: XPipe deletes folders that miss a file.
    fn restore(&self, side: &str, path: &str) -> Result<(), SyncError> {
        let folder = path.rsplit_once('/').map_or(path, |(folder, _)| folder);
        self.git(&["checkout", side, "--", folder]).map(drop)
    }

    fn resolve_json(&self, path: &str, choices: &[(Conflict, Side)]) -> Result<Vec<Conflict>, SyncError> {
        let (base, local, remote) = (self.json(1, path)?, self.json(2, path)?, self.json(3, path)?);
        let (Some(local), Some(remote)) = (local, remote) else {
            return Err(SyncError::Unmergeable(path.into()));
        };
        let mut merge = Merge { file: path, name: self.name_of(path), choices, conflicts: Vec::new() };
        let merged = merge.value("", base.as_ref(), Some(&local), Some(&remote));
        if merge.conflicts.is_empty() {
            self.write(path, &json::to_string(&merged.expect("both sides have a value")))?;
        }
        Ok(merge.conflicts)
    }

    fn resolve_text(&self, path: &str, choices: &[(Conflict, Side)]) -> Result<Option<Conflict>, SyncError> {
        let side = |stage: u8| self.git(&["show", &format!(":{stage}:{path}")]).map(|t| Some(Value::String(t)));
        let conflict = Conflict {
            file: path.into(),
            name: self.name_of(path),
            field: "notes".into(),
            local: side(2)?,
            remote: side(3)?,
        };
        let Some(chosen) = choice(&conflict, choices) else { return Ok(Some(conflict)) };
        self.write(path, chosen.and_then(Value::as_str).unwrap_or_default())?;
        Ok(None)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), SyncError> {
        paths::write_atomic(&self.0.join(path), text)?;
        self.git(&["add", "--", path]).map(drop)
    }

    /// The name of the entry that a file of the folder belongs to.
    fn name_here(&self, path: &str) -> String {
        let entry = path.rsplit_once('/').map(|(folder, _)| self.0.join(folder).join("entry.json"));
        entry
            .and_then(|e| serde_json::from_slice::<Value>(&std::fs::read(e).ok()?).ok())
            .and_then(|v| v.get("name")?.as_str().map(String::from))
            .unwrap_or_else(|| path.into())
    }

    fn name_of(&self, path: &str) -> String {
        let entry = path.rsplit_once('/').map(|(folder, _)| format!("HEAD:{folder}/entry.json"));
        entry
            .and_then(|e| serde_json::from_str::<Value>(&self.git(&["show", &e]).ok()?).ok())
            .and_then(|v| v.get("name")?.as_str().map(String::from))
            .unwrap_or_else(|| path.into())
    }
}

struct Merge<'a> {
    file: &'a str,
    name: String,
    choices: &'a [(Conflict, Side)],
    conflicts: Vec<Conflict>,
}

impl Merge<'_> {
    fn value(
        &mut self,
        field: &str,
        base: Option<&Value>,
        local: Option<&Value>,
        remote: Option<&Value>,
    ) -> Option<Value> {
        if local == remote || remote == base {
            return local.cloned();
        }
        if local == base {
            return remote.cloned();
        }
        if let (Some(Value::Object(l)), Some(Value::Object(r))) = (local, remote)
            && l.get("type") == r.get("type")
            && !local.into_iter().chain(remote).any(is_encrypted)
        {
            let mut out = Map::new();
            for key in l.keys().chain(r.keys().filter(|k| !l.contains_key(*k))) {
                let path = if field.is_empty() { key.clone() } else { format!("{field}.{key}") };
                if let Some(value) = self.value(&path, base.and_then(|b| b.get(key)), l.get(key), r.get(key)) {
                    out.insert(key.clone(), value);
                }
            }
            return Some(Value::Object(out));
        }
        let conflict = Conflict {
            file: self.file.into(),
            name: self.name.clone(),
            field: field.into(),
            local: local.cloned(),
            remote: remote.cloned(),
        };
        match choice(&conflict, self.choices) {
            Some(value) => value.cloned(),
            None => {
                self.conflicts.push(conflict);
                None
            }
        }
    }
}

/// What the user chose. A choice counts only for the values the user saw.
fn choice<'a>(conflict: &'a Conflict, choices: &[(Conflict, Side)]) -> Option<Option<&'a Value>> {
    let (_, side) = choices.iter().find(|(c, _)| c == conflict)?;
    Some(match side {
        Side::Local => conflict.local.as_ref(),
        Side::Remote => conflict.remote.as_ref(),
    })
}

/// Paths in conflict, with the stages each one has: base, local, remote.
fn unmerged(listing: &str) -> Vec<(String, [bool; 3])> {
    let mut out: Vec<(String, [bool; 3])> = Vec::new();
    for line in listing.split('\0') {
        let Some((info, path)) = line.split_once('\t') else { continue };
        let Some(stage @ 1..=3) = info.rsplit(' ').next().and_then(|s| s.parse::<usize>().ok()) else { continue };
        match out.iter_mut().find(|(p, _)| p == path) {
            Some((_, stages)) => stages[stage - 1] = true,
            None => {
                let mut stages = [false; 3];
                stages[stage - 1] = true;
                out.push((path.into(), stages));
            }
        }
    }
    out
}

fn last_lines(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(3)..].join(" ")
}

/// Clones a vault repository. A folder that already exists is kept as it is.
pub fn clone(remote: &str, dir: &Path) -> Result<(), SyncError> {
    if dir.join(".git").is_dir() {
        return Ok(());
    }
    download(remote, dir)?;
    if vault::version(dir).is_none() {
        discard(dir)?;
        return Err(SyncError::NotAVault);
    }
    Ok(team::remember(dir)?)
}

/// Makes the vault of a team in a repository that does not have one yet.
pub fn create_team(name: &str, remote: &str, dir: &Path) -> Result<(), SyncError> {
    if dir.join(".git").is_dir() {
        return Err(SyncError::AlreadyAVault);
    }
    download(remote, dir)?;
    let create = || {
        if vault::version(dir).is_some() {
            return Err(SyncError::AlreadyAVault);
        }
        team::write_new(dir, name, &rfc3339(now()))?;
        let repo = Repo(dir);
        repo.commit_local()?;
        let branch = repo.git(&["symbolic-ref", "--short", "HEAD"])?;
        let target = format!("HEAD:refs/heads/{}", branch.trim());
        repo.git_within(&["push", "-q", "origin", &target], NETWORK_TIMEOUT).map(drop)
    };
    create().or_else(|error| discard(dir).and(Err(error)))
}

/// Puts a vault that is only on this PC in an empty repository. If it fails the vault stays as it was.
pub fn connect(remote: &str, dir: &Path) -> Result<(), SyncError> {
    let _lock = Lock::acquire(dir).map_err(SyncError::Lock)?;
    if is_repository(dir) {
        return Err(SyncError::AlreadyAVault);
    }
    // The repository is prepared elsewhere, and moved into the vault only once it is sent.
    let aside = dir.with_extension("connecting");
    if aside.exists() {
        discard(&aside)?;
    }
    download(remote, &aside)?;
    let send = || {
        let repo = Repo(&aside);
        if !repo.git(&["for-each-ref"])?.is_empty() {
            return Err(SyncError::NotEmpty);
        }
        repo.git(&["config", "core.worktree", &dir.to_string_lossy()])?;
        repo.git(&["add", "-A", "--", &dir.to_string_lossy()])?;
        repo.git_within(&["commit", "-q", "-m", MESSAGE], NETWORK_TIMEOUT)?;
        let branch = repo.git(&["symbolic-ref", "--short", "HEAD"])?;
        let target = format!("HEAD:refs/heads/{}", branch.trim());
        repo.git_within(&["push", "-q", "origin", &target], NETWORK_TIMEOUT)?;
        repo.git(&["config", "--unset", "core.worktree"])?;
        let git = dir.join(".git");
        Ok(std::fs::rename(aside.join(".git"), &git).map_err(|source| PathsError::Write { path: git, source })?)
    };
    let sent = send();
    discard(&aside).and(sent)
}

/// Removes a clone made a moment ago, with nothing of the user in it.
fn discard(dir: &Path) -> Result<(), SyncError> {
    Ok(std::fs::remove_dir_all(dir).map_err(|source| PathsError::Write { path: dir.into(), source })?)
}

fn download(remote: &str, dir: &Path) -> Result<(), SyncError> {
    let parent = dir.parent().unwrap_or(dir);
    std::fs::create_dir_all(parent).map_err(|source| PathsError::Write { path: parent.into(), source })?;
    let target = dir.to_string_lossy();
    // A repository can contain symbolic links to files outside of it.
    let args = ["clone", "-q", "-c", "core.symlinks=false", "--", remote, &target];
    Repo(parent).git_within(&args, NETWORK_TIMEOUT).map(drop)
}

/// Ids of the entries that a repository synchronizes; none if it is not one.
pub fn tracked_entries(dir: &Path) -> HashSet<String> {
    let files = Repo(dir).git(&["ls-files", "-z", "--", "stores/*/entry.json"]).unwrap_or_default();
    files.split('\0').filter_map(|f| f.split('/').nth(1)).map(String::from).collect()
}

/// The address of the first remote of a repository, if it has one.
pub fn remote_url(dir: &Path) -> Option<String> {
    if !is_repository(dir) {
        return None;
    }
    // One program for the name and the address: this is most of the time that reading a vault takes.
    let remotes = Repo(dir).git(&["remote", "--verbose"]).ok()?;
    let (_, address) = remotes.lines().next()?.split_once('\t')?;
    Some(address.rsplit_once(" (fetch)")?.0.to_string())
}

/// Sends and receives the changes of a clone.
///
/// Fields changed on one side only are merged. For the others it returns
/// [`Outcome::Conflicts`]: call it again with the user's choices. A vault without a repository has nothing to do.
pub fn sync(dir: &Path, choices: &[(Conflict, Side)]) -> Result<Outcome, SyncError> {
    if !is_repository(dir) {
        return Ok(Outcome::Synced { received: false, sent: false });
    }
    let repo = Repo(dir);
    let locked = || Lock::acquire(dir).map_err(SyncError::Lock);
    let branch = repo.git(&["symbolic-ref", "--short", "HEAD"])?.trim().to_string();
    let upstream = format!("origin/{branch}");
    let mut received = false;
    for attempt in 1.. {
        repo.git_within(&["fetch", "-q", "origin"], NETWORK_TIMEOUT)?;
        {
            let _lock = locked()?;
            let attributes: PathBuf = dir.join(".git").join("info").join("attributes");
            paths::write_atomic(&attributes, ATTRIBUTES)?;
            if repo.run(&["merge-base", "--is-ancestor", "HEAD", &upstream], LOCAL_TIMEOUT)?.success()
                && repo.git(&["status", "--porcelain"])?.is_empty()
            {
                received |= !repo.test(&["diff", "--quiet", "HEAD", &upstream])?;
                repo.git(&["merge", "-q", "--ff-only", &upstream])?;
                team::remember(dir)?;
                return Ok(Outcome::Synced { received, sent: false });
            }
            let version = repo.git(&["show", &format!("{upstream}:vaultversion")])?;
            if !vault::is_writable(&version) {
                return Err(SyncError::UnsupportedVersion(version.trim().into()));
            }
            team::remember(dir)?;
            if team::is_shared(dir) {
                // Before the commit: afterwards it would stay in the history.
                repo.git(&["add", "-A", "--", "."])?;
                repo.check(&repo.git(&["diff", "--cached", "--name-only", "--no-renames", "-z", "HEAD"])?)?;
            }
            repo.commit_local()?;
            if !repo.test(&["merge-base", "--is-ancestor", &upstream, "HEAD"])? {
                let conflicts = repo.merge(&upstream, choices)?;
                if !conflicts.is_empty() {
                    return Ok(Outcome::Conflicts(conflicts));
                }
                received = true;
            }
            if team::is_shared(dir) {
                repo.check_outgoing(&upstream)?;
            }
        }
        let output = repo.run(&["push", "-q", "origin", &format!("HEAD:refs/heads/{branch}")], NETWORK_TIMEOUT)?;
        if output.success() {
            return Ok(Outcome::Synced { received, sent: true });
        }
        // Someone else pushed in the meantime: fetch and merge again.
        if attempt >= ATTEMPTS || !output.stderr.contains("[rejected]") {
            return Err(SyncError::Git { step: "push".into(), message: last_lines(&output.stderr) });
        }
        thread::sleep(Duration::from_secs(1) * attempt);
    }
    unreachable!("the loop only ends by returning")
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    struct Lab {
        _root: tempfile::TempDir,
        a: PathBuf,
        b: PathBuf,
    }

    fn write(dir: &Path, path: &str, value: &Value) {
        paths::write_atomic(&dir.join(path), &json::to_string(value)).unwrap();
    }

    fn read(dir: &Path, path: &str) -> Value {
        serde_json::from_slice(&std::fs::read(dir.join(path)).unwrap()).unwrap()
    }

    fn entry(name: &str) -> Value {
        json!({"uuid": "x", "name": name, "color": null, "future": {"kept": 1}, "tags": []})
    }

    #[test]
    fn reads_the_address_of_the_first_remote() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| Repo(dir.path()).git(args).unwrap();
        git(&["init", "-q"]);
        assert_eq!(remote_url(dir.path()), None);
        git(&["remote", "add", "a", "C:/my vaults/a.git"]);
        git(&["remote", "add", "b", "git@example.com:b.git"]);
        assert_eq!(remote_url(dir.path()).as_deref(), Some("C:/my vaults/a.git"));
    }

    /// Two PCs that share a vault with the entries `x` and `y`.
    fn lab() -> Lab {
        let root = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| Repo(root.path()).git(args).unwrap();
        git(&["init", "-q", "--bare", "-b", "master", "remote.git"]);
        let remote = root.path().join("remote.git").to_string_lossy().into_owned();
        let (seed, a, b) = (root.path().join("seed"), root.path().join("a"), root.path().join("b"));
        assert!(matches!(clone(&remote, &seed), Err(SyncError::NotAVault)));
        git(&["clone", "-q", &remote, "seed"]);
        write(&seed, "stores/x/entry.json", &entry("x"));
        write(
            &seed,
            "stores/x/store.json",
            &json!({"type": "ssh", "host": "old", "port": 22, "key": {"secrets": [1]}}),
        );
        write(&seed, "stores/y/entry.json", &entry("y"));
        write(&seed, "stores/y/store.json", &json!({"type": "local"}));
        std::fs::write(seed.join("vaultversion"), "25.4").unwrap();
        std::fs::write(seed.join(".gitattributes"), "* text=auto eol=lf\n").unwrap();
        identify(&seed);
        Repo(&seed).commit_local().unwrap();
        Repo(&seed).git(&["push", "-q", "origin", "HEAD:refs/heads/master"]).unwrap();
        for dir in [&a, &b] {
            clone(&remote, dir).unwrap();
            identify(dir);
        }
        Lab { _root: root, a, b }
    }

    pub fn identify(dir: &Path) {
        for (key, value) in [("user.name", "t"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
            Repo(dir).git(&["config", key, value]).unwrap();
        }
    }

    #[test]
    fn a_vault_of_this_pc_goes_in_an_empty_repository() {
        let root = tempfile::tempdir().unwrap();
        Repo(root.path()).git(&["init", "-q", "--bare", "-b", "master", "remote.git"]).unwrap();
        let remote = root.path().join("remote.git").to_string_lossy().into_owned();
        // A repository above is not the one of the vault.
        Repo(root.path()).git(&["init", "-q"]).unwrap();
        Repo(root.path()).git(&["remote", "add", "origin", "elsewhere"]).unwrap();
        let (mine, late, other) = (root.path().join("mine"), root.path().join("late"), root.path().join("other"));
        vault::create(&mine).unwrap();
        vault::create(&late).unwrap();
        assert_eq!(remote_url(&mine), None);
        assert_eq!(sync(&mine, &[]).unwrap(), Outcome::Synced { received: false, sent: false });
        assert!(connect(&root.path().join("nowhere").to_string_lossy(), &mine).is_err() && !is_repository(&mine));

        connect(&remote, &mine).unwrap();
        assert!(remote_url(&mine).is_some());
        assert!(matches!(connect(&remote, &late), Err(SyncError::NotEmpty)) && !is_repository(&late));
        assert!(!root.path().join("mine.connecting").exists() && !root.path().join("late.connecting").exists());
        assert_eq!(sync(&mine, &[]).unwrap(), Outcome::Synced { received: false, sent: false }, "all was sent");

        clone(&remote, &other).unwrap();
        for file in ["vaultkey", "vaultversion"] {
            assert_eq!(std::fs::read(other.join(file)).unwrap(), std::fs::read(mine.join(file)).unwrap());
        }
        write(&mine, "stores/x/entry.json", &entry("x"));
        assert_eq!(sync(&mine, &[]).unwrap(), Outcome::Synced { received: false, sent: true });
        assert_eq!(sync(&other, &[]).unwrap(), Outcome::Synced { received: true, sent: false });
    }

    #[test]
    fn merges_fields_and_asks_about_the_rest() {
        let Lab { a, b, _root } = lab();
        assert_eq!(sync(&a, &[]).unwrap(), Outcome::Synced { received: false, sent: false });
        let store = "stores/x/store.json";
        write(&a, store, &json!({"type": "ssh", "host": "a", "port": 1, "key": {"secrets": [1]}}));
        write(&b, store, &json!({"type": "ssh", "host": "b", "port": 22, "key": {"secrets": [2]}, "new": true}));
        assert_eq!(sync(&a, &[]).unwrap(), Outcome::Synced { received: false, sent: true });
        let Outcome::Conflicts(conflicts) = sync(&b, &[]).unwrap() else { panic!("the host has two new values") };
        assert_eq!(conflicts.iter().map(|c| (c.name.as_str(), c.field.as_str())).collect::<Vec<_>>(), [("x", "host")]);
        assert_eq!(read(&b, store)["host"], "b", "nothing changes until the user chooses");

        // A newer value invalidates the choice made for the old one.
        let choices = [(conflicts[0].clone(), Side::Remote)];
        write(&a, store, &json!({"type": "ssh", "host": "a2", "port": 1, "key": {"secrets": [1]}}));
        sync(&a, &[]).unwrap();
        let Outcome::Conflicts(newer) = sync(&b, &choices).unwrap() else { panic!("the remote value changed") };
        let done = sync(&b, &[(newer[0].clone(), Side::Remote)]).unwrap();
        assert_eq!(done, Outcome::Synced { received: true, sent: true });
        let merged = json!({"type": "ssh", "host": "a2", "port": 1, "key": {"secrets": [2]}, "new": true});
        assert_eq!(read(&b, store), merged);
        assert_eq!(sync(&a, &[]).unwrap(), Outcome::Synced { received: true, sent: false });
        assert_eq!(read(&a, store), merged);
    }

    #[test]
    fn a_change_survives_a_deletion() {
        let Lab { a, b, _root } = lab();
        std::fs::remove_dir_all(a.join("stores/x")).unwrap();
        std::fs::remove_dir_all(a.join("stores/y")).unwrap();
        sync(&a, &[]).unwrap();
        write(&b, "stores/x/entry.json", &entry("renamed"));
        assert_eq!(sync(&b, &[]).unwrap(), Outcome::Synced { received: true, sent: true });
        sync(&a, &[]).unwrap();
        for dir in [&a, &b] {
            assert_eq!(read(dir, "stores/x/entry.json")["name"], "renamed");
            assert!(dir.join("stores/x/store.json").exists() && !dir.join("stores/y").exists());
        }
    }

    #[test]
    fn does_not_write_an_unknown_format() {
        let Lab { a, b, _root } = lab();
        std::fs::write(a.join("vaultversion"), "26.0").unwrap();
        Repo(&a).commit_local().unwrap();
        Repo(&a).git(&["push", "-q"]).unwrap();
        write(&b, "stores/x/entry.json", &entry("renamed"));
        assert!(matches!(sync(&b, &[]), Err(SyncError::UnsupportedVersion(_))));
    }
}
