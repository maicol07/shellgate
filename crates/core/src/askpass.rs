//! `ssh` starts this program again when it needs a password.

use std::{path::Path, process::Command};

use serde::{Deserialize, Serialize};

use crate::{
    catalog::Catalog,
    hop::Route,
    password::{Password, PasswordError},
    ssh_config::Host,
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
    Password(#[from] PasswordError),
}

#[derive(Serialize, Deserialize)]
struct Request {
    vault: Option<std::path::PathBuf>,
    workspace: Option<String>,
    /// The hosts of the generated SSH configuration that this `ssh` crosses.
    hosts: Vec<String>,
    interactive: bool,
}

/// Makes `ssh` ask `cli` for its passwords. Returns whether this route has any.
pub fn prepare(command: &mut Command, catalog: &Catalog, route: &Route, cli: &Path, interactive: bool) -> bool {
    let chain = catalog.chain(route);
    if !chain.iter().any(|h| h.password.is_some() || h.passphrase.is_some()) {
        return false;
    }
    let workspace = catalog.workspace();
    let request = Request {
        vault: workspace.only.clone(),
        workspace: workspace.only.is_none().then(|| workspace.name.clone()),
        hosts: chain.into_iter().map(|h| h.alias).collect(),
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
    let mut chain = catalog.ssh_hosts();
    chain.retain(|h| request.hosts.contains(&h.alias));
    match secret(&chain, prompt) {
        Some(password) => Ok(Answer::Password(password.read()?)),
        None if request.interactive => Ok(Answer::AskUser),
        None => Ok(Answer::Refuse),
    }
}

/// The prompt does not say the port or the way: when several hosts of the chain have the same
/// user and name, all of them must be allowed to receive the same password.
fn secret<'a>(chain: &'a [Host], prompt: &str) -> Option<&'a Password> {
    let mut found = chain.iter().filter_map(|h| h.answer(prompt));
    let first = found.next()?;
    first.filter(|_| found.all(|other| other == first))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_does_not_get_the_password_of_its_namesake() {
        let host = |user: Option<&str>, password: Option<&str>| Host {
            alias: "sg-a".into(),
            host: "a".into(),
            port: None,
            user: user.map(Into::into),
            identity_file: None,
            jump: None,
            agent: None,
            password: password.and_then(|p| Password::from_setting(p, "")),
            passphrase: None,
            target: String::new(),
            known_as: Vec::new(),
        };
        let seen = host(Some("me"), Some("op://a/b/c"));
        let is_given = |other: Host| secret(&[seen.clone(), other], "me@a's password: ").is_some();
        assert!(is_given(seen.clone()) && is_given(host(Some("you"), None)));
        assert!(!is_given(host(Some("me"), None)) && !is_given(host(Some("me"), Some("op://a/b/d"))));
        assert!(!is_given(host(None, None)), "ssh may choose the same user");
    }
}
