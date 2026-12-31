use crate::quote;

/// One step into a nested system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hop {
    /// `alias` is a host of the generated SSH configuration, jump hosts included.
    Ssh {
        alias: String,
    },
    Docker {
        context: String,
        container: String,
    },
    Wsl {
        distribution: String,
        user: Option<String>,
    },
    Kube {
        cluster: Cluster,
        pod: String,
    },
    /// An EC2 instance through AWS Systems Manager.
    Ssm {
        profile: Profile,
        instance: String,
    },
}

/// Where `kubectl` looks for pods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cluster {
    pub config: Option<String>,
    pub context: String,
    pub namespace: Option<String>,
}

impl Cluster {
    pub fn command(&self, rest: &[&str]) -> Vec<String> {
        let mut out = strings(&["kubectl"]);
        let options =
            [("--kubeconfig", &self.config), ("--context", &Some(self.context.clone())), ("-n", &self.namespace)];
        for (option, value) in options {
            out.extend(value.iter().flat_map(|v| strings(&[option, v])));
        }
        prefixed_owned(out, strings(rest))
    }
}

/// An account and a region of the `aws` program of this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub region: Option<String>,
}

impl Profile {
    pub fn command(&self, rest: &[&str]) -> Vec<String> {
        let mut out = strings(&["aws", "--no-cli-pager", "--profile", &self.name]);
        out.extend(self.region.iter().flat_map(|r| strings(&["--region", r])));
        prefixed_owned(out, strings(rest))
    }
}

/// How to reach a system, and the shell to start there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Route {
    pub hops: Vec<Hop>,
    /// `None` starts the default shell of the last system.
    pub shell: Option<Vec<String>>,
    pub elevated: bool,
    /// What tells apart the SSH server of the first hop: see [`Host::target`](crate::ssh_config::Host::target).
    pub server: Option<String>,
}

const DEFAULT_SHELL: &str = "command -v bash >/dev/null 2>&1 && exec bash || exec sh";

impl Route {
    /// The local command that opens an interactive shell.
    pub fn shell_command(&self) -> Vec<String> {
        let shell = match (&self.shell, self.needs_sudo()) {
            (Some(shell), true) => Some(prefixed(&["sudo"], shell)),
            (None, true) => Some(strings(&["sudo", "-i"])),
            (shell, false) => shell.clone(),
        };
        self.wrap(shell, true)
    }

    /// The local command that runs `command` in the last system.
    pub fn run_command(&self, command: &[String], tty: bool) -> Vec<String> {
        let command = if self.needs_sudo() { prefixed(&["sudo"], command) } else { command.to_vec() };
        self.wrap(Some(command), tty)
    }

    /// Images rarely have `sudo`, and Docker can enter as root by itself.
    fn needs_sudo(&self) -> bool {
        self.elevated && !matches!(self.hops.last(), Some(Hop::Docker { .. }))
    }

    fn wrap(&self, command: Option<Vec<String>>, tty: bool) -> Vec<String> {
        self.hops
            .iter()
            .rev()
            .enumerate()
            .fold(command, |inner, (i, hop)| Some(hop.wrap(inner, tty, self.elevated && i == 0)))
            .unwrap_or_else(local_shell)
    }
}

#[cfg(windows)]
fn local_shell() -> Vec<String> {
    strings(&["powershell.exe", "-NoLogo"])
}

/// A login shell, as in every terminal of macOS.
#[cfg(not(windows))]
fn local_shell() -> Vec<String> {
    vec![std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into()), "-l".into()]
}

impl Hop {
    /// Turns a command (or the default shell) into one that runs it a level deeper.
    fn wrap(&self, inner: Option<Vec<String>>, tty: bool, as_root: bool) -> Vec<String> {
        match self {
            Hop::Ssh { alias } => {
                let mut out = strings(&["ssh", if tty { "-t" } else { "-T" }, alias]);
                if let Some(inner) = inner {
                    out.push("--".into());
                    out.push(quote::join(&inner));
                }
                out
            }
            Hop::Docker { context, container } => {
                let flags = if tty { "-it" } else { "-i" };
                let mut out = strings(&["docker", "--context", context, "exec", flags]);
                if as_root {
                    out.extend(strings(&["--user", "0"]));
                }
                out.push(container.clone());
                prefixed_owned(out, inner.unwrap_or_else(|| strings(&["sh", "-c", DEFAULT_SHELL])))
            }
            Hop::Wsl { distribution, user } => {
                let mut out = strings(&["wsl.exe", "-d", distribution]);
                if let Some(user) = user {
                    out.extend(strings(&["-u", user]));
                }
                match inner {
                    // A login shell sets PATH: distributions such as NixOS have none without it.
                    Some(inner) => {
                        out.extend(strings(&["--exec", "/bin/sh", "-lc"]));
                        out.push(quote::join(&inner));
                    }
                    None => out.extend(strings(&["--cd", "~"])),
                }
                out
            }
            Hop::Kube { cluster, pod } => {
                let out = cluster.command(&["exec", if tty { "-it" } else { "-i" }, pod, "--"]);
                prefixed_owned(out, inner.unwrap_or_else(|| strings(&["sh", "-c", DEFAULT_SHELL])))
            }
            Hop::Ssm { profile, instance } => {
                let mut out = profile.command(&["ssm", "start-session", "--target", instance]);
                if let Some(inner) = inner {
                    let parameters = serde_json::json!({ "command": [quote::join(&inner)] }).to_string();
                    let document = ["--document-name", "AWS-StartInteractiveCommand", "--parameters", &parameters];
                    out.extend(strings(&document));
                }
                out
            }
        }
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn prefixed(prefix: &[&str], rest: &[String]) -> Vec<String> {
    prefixed_owned(strings(prefix), rest.to_vec())
}

fn prefixed_owned(mut prefix: Vec<String>, rest: Vec<String>) -> Vec<String> {
    prefix.extend(rest);
    prefix
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ssh() -> Hop {
        Hop::Ssh { alias: "web".into() }
    }
    fn docker() -> Hop {
        Hop::Docker { context: "default".into(), container: "app".into() }
    }

    #[test]
    fn nests_from_the_inside_out() {
        let route = Route { hops: vec![ssh(), docker()], ..Default::default() };
        assert_eq!(
            route.run_command(&strings(&["echo", "it's"]), false),
            strings(&["ssh", "-T", "web", "--", r"'docker' '--context' 'default' 'exec' '-i' 'app' 'echo' 'it'\''s'"]),
        );
    }

    #[test]
    fn enters_pods_and_instances() {
        let cluster = Cluster { config: None, context: "c".into(), namespace: Some("shop".into()) };
        let route = Route { hops: vec![ssh(), Hop::Kube { cluster, pod: "web".into() }], ..Default::default() };
        assert_eq!(
            route.run_command(&strings(&["id"]), true)[4],
            "'kubectl' '--context' 'c' '-n' 'shop' 'exec' '-it' 'web' '--' 'id'"
        );
        let profile = Profile { name: "p".into(), region: None };
        let route = Route { hops: vec![Hop::Ssm { profile, instance: "i-1".into() }], ..Default::default() };
        assert_eq!(route.shell_command().join(" "), "aws --no-cli-pager --profile p ssm start-session --target i-1");
        assert_eq!(route.run_command(&strings(&["a\"b"]), true).pop().unwrap(), r#"{"command":["'a\"b'"]}"#);
    }

    #[test]
    fn default_shells() {
        assert_eq!(Route { hops: vec![ssh()], ..Default::default() }.shell_command(), strings(&["ssh", "-t", "web"]));
        let docker = Hop::Docker { context: "default".into(), container: "web".into() };
        let inside = Route { hops: vec![ssh(), docker], elevated: true, ..Default::default() };
        assert_eq!(
            inside.run_command(&strings(&["id"]), false).last().unwrap(),
            &quote::join(&strings(&["docker", "--context", "default", "exec", "-i", "--user", "0", "web", "id"]))
        );
        let root = Route { hops: vec![ssh()], elevated: true, ..Default::default() };
        assert_eq!(root.shell_command(), strings(&["ssh", "-t", "web", "--", "'sudo' '-i'"]));
    }
}
