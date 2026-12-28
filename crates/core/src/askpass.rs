//! `ssh` starts this program again when it needs a password.

use std::{path::Path, process::Command};

use serde::{Deserialize, Serialize};

use crate::{
    catalog::{Catalog, ResolveError},
    password::{Password, PasswordError},
    vault::VaultError,
    workspace::{Workspace, WorkspaceError},
};

/// Tells `shellgate` that `ssh` started it, and for which connection.
pub const VARIABLE: &str = "SHELLGATE_ASKPASS";

#[derive(Debug, thiserror::Error)]
pub enum AskpassError {
    #[error("{VARIABLE} is malformed: {0}")]
    Request(#[from] serde_json::Error),
    #[error(transparent)]
    Workspace(#[from] WorkspaceError),
    #[error(transparent)]
    Vault(#[from] VaultError),
    #[error(transparent)]
    Resolve(#[from] ResolveError),
    #[error(transparent)]
    Password(#[from] PasswordError),
}

#[derive(Serialize, Deserialize)]
struct Request {
    vault: Option<std::path::PathBuf>,
    workspace: Option<String>,
    id: String,
    interactive: bool,
}

/// Makes `ssh` ask `cli` for its passwords. Returns whether this connection has any.
pub fn prepare(command: &mut Command, catalog: &Catalog, id: &str, cli: &Path, interactive: bool) -> bool {
    let chain = catalog.route(id).map(|r| catalog.chain(&r)).unwrap_or_default();
    if !chain.iter().any(|h| h.password.is_some() || h.passphrase.is_some()) {
        return false;
    }
    let workspace = catalog.workspace();
    let request = Request {
        vault: workspace.only.clone(),
        workspace: workspace.only.is_none().then(|| workspace.name.clone()),
        id: id.into(),
        interactive,
    };
    command
        .env("SSH_ASKPASS", cli)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env(VARIABLE, serde_json::to_string(&request).expect("the request serializes"));
    true
}

pub enum Answer {
    Password(String),
    /// Something else, such as an unknown host key: the user must answer.
    AskUser,
    /// Nobody is looking at a terminal.
    Refuse,
}

pub fn answer(request: &str, prompt: &str) -> Result<Answer, AskpassError> {
    let request: Request = serde_json::from_str(request)?;
    let catalog = Catalog::load(&Workspace::choose(request.vault, request.workspace.as_deref())?)?;
    let chain = catalog.chain(&catalog.route(&request.id)?);
    let found: Vec<&Password> = chain.iter().filter_map(|h| h.answer(prompt)).collect();
    match found.split_first() {
        // The same user and host with two passwords, on different ports: do not guess.
        Some((first, rest)) if rest.iter().all(|p| p == first) => Ok(Answer::Password(first.read()?)),
        _ if request.interactive => Ok(Answer::AskUser),
        _ => Ok(Answer::Refuse),
    }
}
