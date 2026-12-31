use std::{fmt::Write, path::Path};

use crate::password::Password;

/// A host of the generated configuration.
#[derive(Clone, PartialEq, Eq)]
pub struct Host {
    pub alias: String,
    pub host: String,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub identity_file: Option<String>,
    pub jump: Option<String>,
    /// Pipe of the SSH agent to ask, if not the usual one.
    pub agent: Option<String>,
    pub password: Option<Password>,
    /// `user@host:port`, then the same for each gateway after a `via`. Whoever changes the way
    /// to a server could put one of their own in its place.
    pub target: String,
    /// Password of the key file.
    pub passphrase: Option<Password>,
    /// Other public names of the same system, that the user may have already connected to.
    pub known_as: Vec<String>,
}

impl Host {
    /// What to give to `prompt`, written by `ssh`; `None` if it is not about this host. The inner
    /// `None` is a password of this host that nobody may give, not even another host of the same name.
    ///
    /// `ssh` puts the user and the host in front of what the server sends, so
    /// a server cannot ask for the password of another one.
    pub fn answer(&self, prompt: &str) -> Option<Option<&Password>> {
        let prompt = prompt.trim();
        if let Some(file) = &self.identity_file
            && prompt == format!("Enter passphrase for key '{file}':")
        {
            // Only the local `ssh` reads it.
            return self.passphrase.as_ref().map(Some);
        }
        let prompt = prompt.to_lowercase();
        let login = match prompt.strip_prefix('(') {
            Some(rest) => rest.split_once(") ").filter(|(_, rest)| rest.ends_with("password:"))?.0,
            None => prompt.strip_suffix("'s password:")?,
        };
        let (user, host) = login.rsplit_once('@')?;
        // Without a user `ssh` chooses it: it could be anyone.
        let is_user = self.user.as_ref().is_none_or(|u| u.to_lowercase() == user);
        (is_user && self.host.to_lowercase() == host).then_some(self.password.as_ref())
    }

    /// The keys that the user accepted for this system under another name, as lines for this one.
    ///
    /// `ssh` still checks the key: it only no longer asks again for a system that it already knows.
    // ponytail: does not find hashed names, that would need the HMAC of each one.
    fn known_keys(&self, known_hosts: &str) -> Vec<String> {
        let shown = |name: &str| match self.port {
            None | Some(22) => name.to_lowercase(),
            Some(port) => format!("[{}]:{port}", name.to_lowercase()),
        };
        let (own, others) = (shown(&self.host), self.known_as.iter().map(|n| shown(n)).collect::<Vec<_>>());
        let lines = known_hosts.lines().map(|l| l.split_whitespace().collect::<Vec<_>>());
        let (marked, plain): (Vec<_>, Vec<_>) = lines.partition(|w| w.first().is_some_and(|w| w.starts_with('@')));
        let is_revoked = |key: &str| marked.iter().any(|w| w[0] == "@revoked" && w.get(3) == Some(&key));
        let mut keys = Vec::new();
        for words in plain {
            let [names, kind, key, ..] = words[..] else { continue };
            let names: Vec<String> = names.split(',').map(str::to_lowercase).collect();
            if names.contains(&own) {
                return Vec::new();
            }
            if others.iter().any(|o| names.contains(o)) && !is_revoked(key) {
                keys.push(format!("{own} {kind} {key}"));
            }
        }
        keys.sort();
        keys.dedup();
        keys
    }
}

/// Values come from a synchronized vault. A line break or a quote in one of
/// them would add options such as `ProxyCommand`, which runs local programs.
pub fn is_safe(value: &str) -> bool {
    !value.is_empty() && !value.starts_with('-') && !value.contains(|c: char| c.is_control() || c == '"')
}

/// `ssh` expands `%h` and `%r` inside commands of the user's own configuration,
/// so names are limited to characters that no shell interprets.
pub fn is_host(value: &str) -> bool {
    is_safe(value) && value.chars().all(|c| c.is_alphanumeric() || ".-_:[]".contains(c))
}

pub fn is_user(value: &str) -> bool {
    is_safe(value) && value.chars().all(|c| c.is_alphanumeric() || ".-_@+\\".contains(c))
}

/// The socket of an SSH agent on this Mac.
#[cfg(not(windows))]
pub fn is_pipe(value: &str) -> bool {
    is_local_file(value) && !value.contains('\\')
}

/// The named pipe of an SSH agent on this PC.
#[cfg(windows)]
pub fn is_pipe(value: &str) -> bool {
    value
        .strip_prefix(r"\\.\pipe\")
        .is_some_and(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)))
}

/// A file on a local drive. A network path would send the Windows credentials
/// to a server chosen by the vault, and `ssh` expands `%` and `${}`.
/// macOS can mount a server when something is read under `/net` or `/Network`.
pub fn is_local_file(value: &str) -> bool {
    let root = value.strip_prefix('/').filter(|p| {
        cfg!(not(windows)) && !p.split('/').next().is_some_and(|top| ["net", "network"].contains(&&*top.to_lowercase()))
    });
    let path = value.strip_prefix("~/").or(root).or_else(|| {
        let (drive, rest) = value.split_once(':')?;
        (drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic()).then(|| rest.strip_prefix(['/', '\\']))?
    });
    is_safe(value)
        && path.is_some_and(|p| {
            !p.contains(['%', '$', '*', '?', ':'])
                && !p.starts_with(['/', '\\'])
                && p.split(['/', '\\']).all(|c| c != "..")
        })
}

/// The configuration, and the content of `keys_file`: what the user's `known_hosts` has under other names.
pub fn render(hosts: &[Host], known_hosts: &str, keys_file: &Path) -> (String, String) {
    let mut out = String::from("# Generated by Shellgate. Changes are overwritten.\n");
    let mut all_keys = out.clone();
    let keys_file = keys_file.to_string_lossy().replace('\\', "/");
    for h in hosts {
        let keys = h.known_keys(known_hosts);
        let mut option = |name: &str, value: &str| writeln!(out, "{name} \"{value}\"").expect("writing to a string");
        option("\nHost", &h.alias);
        option("  HostName", &h.host);
        if let Some(user) = &h.user {
            option("  User", user);
        }
        if let Some(file) = &h.identity_file {
            option("  IdentityFile", file);
            // Servers close the connection after a few keys, and an agent may hold many.
            option("  IdentitiesOnly", "yes");
        }
        if let Some(jump) = &h.jump {
            option("  ProxyJump", jump);
        }
        if let Some(agent) = &h.agent {
            // Inside quotes `ssh` reads a backslash as an escape character.
            option("  IdentityAgent", &agent.replace('\\', "/"));
        }
        if h.password.is_some() {
            // The answer would be the same wrong password again.
            option("  NumberOfPasswordPrompts", "1");
        }
        if let Some(port) = h.port {
            writeln!(out, "  Port {port}").expect("writing to a string");
        }
        if !keys.is_empty() {
            // `ssh` adds the new keys to the first one.
            writeln!(out, "  UserKnownHostsFile \"~/.ssh/known_hosts\" \"{keys_file}\"").expect("writing to a string");
            all_keys.extend(keys.iter().map(|k| format!("{k}\n")));
        }
    }
    (out, all_keys)
}

/// The concrete host names of an OpenSSH configuration.
// ponytail: does not follow `Include`, add it when a real configuration needs it.
pub fn host_names(config: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in config.lines() {
        let mut words = line.split([' ', '\t', '=']).filter(|w| !w.is_empty());
        if words.next().is_some_and(|w| w.eq_ignore_ascii_case("host")) {
            for name in words.take_while(|w| !w.starts_with('#')) {
                let name = name.trim_matches('"');
                if is_host(name) && !names.iter().any(|n| n == name) {
                    names.push(name.to_string());
                }
            }
        }
    }
    names
}

/// A host alias made of the connection name. The prefix, and the lack of dots,
/// keep a connection called `github.com` from replacing the real host.
pub fn slug(name: &str) -> String {
    let mapped: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let words: Vec<&str> = mapped.split('-').filter(|w| !w.is_empty()).collect();
    format!("sg-{}", if words.is_empty() { "host".into() } else { words.join("-") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_injected_options() {
        assert!(is_safe("web.example.com") && is_safe("C:/my keys/id"));
        for bad in ["", "-oProxyCommand=x", "a\nProxyCommand calc", "a\" b"] {
            assert!(!is_safe(bad), "{bad:?}");
        }
        assert!(is_host("[fe80::1]") && is_user(r"CORP\me") && is_user("è@example.com"));
        for bad in ["a b", "a;calc", "$(calc)", "%h", "a`b"] {
            assert!(!is_host(bad) && !is_user(bad), "{bad:?}");
        }
        assert!(is_local_file("C:/k/id") && is_local_file(r"c:\k\id") && is_local_file("~/.ssh/id"));
        for bad in
            [r"\\host\share\id", "//host/id", "C://host/id", "C:/k/../id", "C:/%h", "~/${X}", "id", "C:id", "è:/id"]
        {
            assert!(!is_local_file(bad), "{bad:?}");
        }
        assert_eq!(is_local_file("/Users/me/.ssh/id"), cfg!(not(windows)));
        for bad in ["/net/host/id", "/Network/x/id", "/a/../net/id"] {
            assert!(!is_local_file(bad), "{bad:?}");
        }
    }

    #[test]
    fn finds_the_keys_accepted_under_another_name() {
        let mut host = Host {
            alias: "sg-a".into(),
            host: "ec2-1.Example".into(),
            port: None,
            user: None,
            identity_file: None,
            jump: None,
            agent: None,
            password: None,
            target: String::new(),
            passphrase: None,
            known_as: vec!["1.2.3.4".into(), "web.example".into()],
        };
        let known = "# x\n1.2.3.4 ssh-ed25519 AAA me\nother,Web.example ssh-rsa BBB\n[1.2.3.4]:2222 ssh-rsa CCC\n\
            1.2.3.5 ssh-rsa DDD\nweb.example ssh-rsa EEE\n@revoked * ssh-rsa EEE\n@cert-authority 1.2.3.4 ssh-rsa FFF\n";
        assert_eq!(host.known_keys(known), ["ec2-1.example ssh-ed25519 AAA", "ec2-1.example ssh-rsa BBB"]);
        let (config, keys) = render(std::slice::from_ref(&host), known, Path::new(r"C:\k n\keys"));
        assert!(config.contains("UserKnownHostsFile \"~/.ssh/known_hosts\" \"C:/k n/keys\"") && keys.contains("AAA\n"));
        assert!(host.known_keys(&format!("{known}ec2-1.example ssh-rsa ZZZ")).is_empty(), "its own key decides");
        host.port = Some(2222);
        assert_eq!(host.known_keys(known), ["[ec2-1.example]:2222 ssh-rsa CCC"]);
        host.known_as.clear();
        assert!(host.known_keys(known).is_empty());
        assert!(!render(&[host], known, Path::new("k")).0.contains("UserKnownHostsFile"));
    }

    #[test]
    fn answers_only_its_own_prompts() {
        let password = Password::from_setting("op://a/b/c", "");
        let host = Host {
            alias: "sg-a".into(),
            host: "A.example".into(),
            port: None,
            user: Some("me".into()),
            identity_file: Some("C:/k".into()),
            jump: None,
            agent: Some(r"\\.\pipe\x".into()),
            password: password.clone(),
            passphrase: None,
            target: String::new(),
            known_as: Vec::new(),
        };
        for prompt in ["me@a.example's password: ", "(me@a.example) Password: "] {
            assert!(host.answer(prompt) == Some(password.as_ref()) && password.is_some(), "{prompt}");
        }
        for prompt in [
            "me@b.example's password: ",
            "(me@b.example) me@a.example's password:",
            "Enter passphrase for key 'C:/k': ",
        ] {
            assert!(host.answer(prompt).is_none(), "{prompt}");
        }
        if cfg!(windows) {
            assert!(is_pipe(r"\\.\pipe\x") && !is_pipe(r"\\host\pipe\x") && !is_pipe(r"\\.\pipe\..\x"));
        } else {
            assert!(is_pipe("/Users/me/Library/Group Containers/x/agent.sock") && !is_pipe("/a/../x"));
            assert!(!is_pipe("x.sock") && !is_pipe("/a/%h") && !is_pipe("/a/${X}") && !is_pipe("SSH_AUTH_SOCK"));
        }
    }

    #[test]
    fn lists_concrete_hosts() {
        let config = "Host a b *.x\n  HostName h\nhost=c\nHost *\nHost a # again\n";
        assert_eq!(host_names(config), ["a", "b", "c"]);
        assert_eq!(slug("Web (Prod).è 1"), "sg-web-prod-1");
    }
}
