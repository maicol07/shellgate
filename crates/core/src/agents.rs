//! What AI agents may see through MCP, and what they did.
//!
//! The choice stays on this PC, in a file of its own: whoever can write in the
//! vault must not be able to enable a connection.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    catalog::{Catalog, Item},
    paths::{self, PathsError},
    workspace::Workspace,
};

#[derive(Debug, thiserror::Error)]
pub enum AgentsError {
    #[error(transparent)]
    Paths(#[from] PathsError),
    #[error("cannot read {}: {source}", path.display())]
    Read { path: PathBuf, source: std::io::Error },
    #[error("{} is malformed: {source}", path.display())]
    Malformed { path: PathBuf, source: serde_json::Error },
}

/// What the user must read before an agent does it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    /// How the agent calls itself.
    pub client: String,
    pub request: Request,
    pub connection: String,
    /// The address, or what else tells it from another with the same name.
    pub detail: String,
    /// The command, the path or the new content.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Request {
    Run,
    Read,
    Create(String),
    Replace(String),
    Start,
    Stop,
    Restart,
    Update,
}

impl Approval {
    /// The answer of the user, valid only for this request.
    pub fn digest(&self) -> String {
        let text = serde_json::to_string(self).expect("requests serialize");
        Sha256::digest(text).iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// Something that an agent did, or tried to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// Seconds since the Unix epoch.
    pub time: u64,
    pub client: String,
    pub tool: String,
    pub connection: String,
    pub detail: String,
    pub outcome: Permission,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    /// Reading an enabled connection needs no confirmation.
    Free,
    Approved,
    Refused,
    /// Nothing asked the user: production systems are read-only.
    Production,
}

impl Catalog {
    /// Which of these connections agents may see, by id.
    ///
    /// The default of the workspace is not for the vaults of the teams: others can add connections there.
    pub fn agent_connections(&self, items: &[Item]) -> Result<BTreeSet<String>, AgentsError> {
        let choices = read_choices(&self.workspace().state_dir()?.join("agents.json"))?;
        Ok(items.iter().map(|i| &i.id).filter(|id| self.is_shown_to_agents(id, &choices)).cloned().collect())
    }

    pub(crate) fn is_shown_to_agents(&self, id: &str, choices: &BTreeMap<String, bool>) -> bool {
        let by_default = || self.workspace().agents_see_all && self.team_of(id).is_none();
        choices.get(id).copied().unwrap_or_else(by_default)
    }
}

impl Workspace {
    pub fn allow_agents(&self, id: &str, allowed: bool) -> Result<(), AgentsError> {
        set_allowed(&self.state_dir()?.join("agents.json"), id, allowed)
    }

    /// Must succeed before the action starts.
    pub fn record(&self, record: &Record) -> Result<(), AgentsError> {
        append(&self.state_dir()?.join("agents.log"), record)
    }

    /// The last actions of the agents, newest first.
    pub fn records(&self, count: usize) -> Result<Vec<Record>, AgentsError> {
        // ponytail: reads the whole file; rotate it if it ever grows to megabytes.
        let text = read(&self.state_dir()?.join("agents.log"))?;
        Ok(text.lines().rev().filter_map(|l| serde_json::from_str(l).ok()).take(count).collect())
    }
}

/// Empty when the file does not exist.
fn read(path: &Path) -> Result<String, AgentsError> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        text => text.map_err(|source| AgentsError::Read { path: path.into(), source }),
    }
}

/// What the user chose, by id. It was a list of the enabled ones.
#[derive(Deserialize)]
#[serde(untagged)]
enum Choices {
    Enabled(BTreeSet<String>),
    Each(BTreeMap<String, bool>),
}

fn read_choices(path: &Path) -> Result<BTreeMap<String, bool>, AgentsError> {
    let text = read(path)?;
    if text.is_empty() {
        return Ok(BTreeMap::new());
    }
    let choices = serde_json::from_str(&text);
    Ok(match choices.map_err(|source| AgentsError::Malformed { path: path.into(), source })? {
        Choices::Enabled(ids) => ids.into_iter().map(|id| (id, true)).collect(),
        Choices::Each(choices) => choices,
    })
}

fn set_allowed(path: &Path, id: &str, allowed: bool) -> Result<(), AgentsError> {
    let mut choices = read_choices(path)?;
    choices.insert(id.into(), allowed);
    Ok(paths::write_atomic(path, &serde_json::to_string_pretty(&choices).expect("choices serialize"))?)
}

fn append(path: &Path, record: &Record) -> Result<(), AgentsError> {
    let line = serde_json::to_string(record).expect("records serialize") + "\n";
    let error = |source| PathsError::Write { path: path.into(), source };
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(error)?;
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(error)?;
    Ok(file.write_all(line.as_bytes()).map_err(error)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_enabled_until_the_user_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("w").join("agents.json");
        assert!(read_choices(&path).unwrap().is_empty());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"["a", "b"]"#).unwrap();
        set_allowed(&path, "a", false).unwrap();
        let choices = BTreeMap::from([("a".to_string(), false), ("b".to_string(), true)]);
        assert_eq!(read_choices(&path).unwrap(), choices, "a refusal is a choice too");
        std::fs::write(&path, "[").unwrap();
        assert!(read_choices(&path).is_err(), "a damaged file enables nothing");
    }

    #[test]
    fn an_answer_is_for_one_request() {
        let request = |text: &str| Approval {
            client: "c".into(),
            request: Request::Run,
            connection: "Box".into(),
            detail: String::new(),
            text: text.into(),
        };
        assert_eq!(request("ls").digest(), request("ls").digest());
        assert_ne!(request("ls").digest(), request("ls ").digest());
    }
}
