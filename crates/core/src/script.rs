//! The scripts of the vault, to run on a connection.

use sha2::{Digest, Sha256};

use crate::{
    catalog::{Catalog, ResolveError},
    hop::Route,
    ssh_config,
};

pub(crate) const UNIX: [&str; 6] = ["sh", "bash", "zsh", "fish", "dash", "ash"];
const POWERSHELL: [&str; 2] = ["powershell", "pwsh"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub id: String,
    pub name: String,
    pub text: String,
    /// `None` runs in the simplest shell of the system.
    pub shell: Option<String>,
}

impl Script {
    /// What the user has just typed.
    pub(crate) fn line(text: &str) -> Self {
        Self { id: String::new(), name: String::new(), text: text.into(), shell: None }
    }

    /// Changes with the text or the shell, so that an approval is only for what the user has seen.
    pub fn digest(&self) -> String {
        let content = format!("{}\0{}", self.shell.as_deref().unwrap_or_default(), self.text);
        Sha256::digest(content).iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The command that runs the script at the end of `route`.
    pub fn command(&self, route: &Route) -> Result<Vec<String>, ResolveError> {
        let on_windows = cfg!(windows) && route.hops.is_empty();
        let shell = self.shell.as_deref();
        let (default, known): (&str, &[&str]) = if on_windows { ("powershell", &POWERSHELL) } else { ("sh", &UNIX) };
        let shell = shell.unwrap_or(default);
        if !known.contains(&shell) {
            return Err(ResolveError::UnsupportedOption("a script for another kind of shell"));
        }
        let option = if on_windows { "-Command" } else { "-c" };
        Ok([shell, option, &self.text].map(String::from).to_vec())
    }
}

impl Catalog {
    /// The scripts that can run by themselves, by name. Those for files need arguments.
    pub fn scripts(&self) -> Vec<Script> {
        // The vault comes from the entry itself: another one may hold an entry with the same id.
        let entries = self.vaults().flat_map(|v| v.entries.iter().map(move |(id, e)| (v, id, e)));
        let mut found: Vec<Script> = entries
            .filter(|(vault, id, _)| self.vault_of(id).is_some_and(|first| std::ptr::eq(first, *vault)))
            .filter_map(|(vault, id, entry)| {
                if entry.type_name != "script" {
                    return None;
                }
                let is = |name: &str| entry.raw[name].as_bool() == Some(true);
                if !is("runnableScript") && !is("initScript") {
                    return None;
                }
                let source = vault.key.open(entry.raw["textSource"].clone())?;
                let text = source["text"].as_str().map(without_shebang).filter(|t| !t.trim().is_empty())?;
                let shell = source["dialect"].as_str().map(String::from);
                Some(Script { id: id.clone(), name: entry.name.clone(), text: text.into(), shell })
            })
            .collect();
        found.sort_by_cached_key(|s| (s.name.to_lowercase(), s.id.clone()));
        found
    }
}

fn without_shebang(text: &str) -> &str {
    match text.strip_prefix("#!") {
        Some(rest) => rest.split_once('\n').map_or("", |(_, rest)| rest),
        None => text,
    }
}

/// Text of others, without what could control the terminal or show it in another order.
pub fn visible(text: &str) -> String {
    let hidden = |c: char| {
        (c.is_control() && c != '\n' && c != '\t')
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
    };
    text.replace(hidden, "\u{FFFD}")
}

/// How to enter a system, when the user wants something else than its usual shell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entrance {
    pub sudo: bool,
    pub shell: Option<String>,
}

impl Entrance {
    pub fn apply(&self, mut route: Route) -> Result<Route, ResolveError> {
        if route.hops.is_empty() && *self != Self::default() {
            return Err(ResolveError::UnsupportedOption("another shell or user on Windows"));
        }
        route.elevated |= self.sudo;
        if let Some(shell) = &self.shell {
            if !ssh_config::is_safe(shell) {
                return Err(ResolveError::Unsafe("shell"));
            }
            route.shell = Some(vec![shell.clone()]);
        }
        Ok(route)
    }

    pub(crate) fn arguments(&self) -> Vec<&str> {
        let shell = self.shell.iter().flat_map(|s| ["--shell", s]);
        self.sudo.then_some("--sudo").into_iter().chain(shell).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hop::Hop;

    #[test]
    fn runs_only_where_the_shell_exists() {
        let script = |shell: Option<&str>| Script {
            id: String::new(),
            name: String::new(),
            text: without_shebang("#!/bin/sh\necho 'a b'\n").into(),
            shell: shell.map(String::from),
        };
        let far = Route { hops: vec![Hop::Ssh { alias: "x".into() }], ..Default::default() };
        let near = Route::default();
        assert_eq!(script(None).command(&far).unwrap(), ["sh", "-c", "echo 'a b'\n"]);
        assert_eq!(script(Some("bash")).command(&far).unwrap()[0], "bash");
        let (here, option, other) = if cfg!(windows) { ("pwsh", "-Command", "bash") } else { ("zsh", "-c", "pwsh") };
        assert_eq!(script(Some(here)).command(&near).unwrap()[..2], [here, option]);
        assert!(script(Some(other)).command(&near).is_err() && script(Some("cmd")).command(&far).is_err());
        let root = Entrance { sudo: true, shell: Some("fish".into()) };
        assert_eq!(root.apply(far).unwrap().shell_command(), ["ssh", "-t", "x", "--", "'sudo' 'fish'"]);
        assert!(root.apply(near).is_err());
    }
}
