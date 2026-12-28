//! Finds which step of a route fails, and why.

use std::time::Duration;

use crate::{
    catalog::{Catalog, ResolveError},
    hop::{Hop, Route},
    process, terminal,
};

/// Time to approve a request of the SSH agent.
const TIMEOUT: Duration = Duration::from_secs(30);

/// One system to cross, and the way to test it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    probe: Probe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Probe {
    Ssh {
        alias: String,
    },
    /// A command outside the system that tells its state.
    State {
        outside: Route,
        command: Vec<String>,
        wanted: &'static str,
    },
    Command {
        route: Route,
        command: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Reason {
    #[error("the host name does not exist")]
    UnknownName,
    #[error("the system does not answer")]
    Unreachable,
    #[error("it accepts connections but does not answer as an SSH server")]
    NoHandshake,
    #[error("its key is new or has changed: open a terminal to check it")]
    HostKey,
    #[error("the SSH agent does not answer: it may be locked or waiting for approval")]
    AgentSilent,
    #[error("the SSH agent is not running")]
    AgentMissing,
    #[error("the SSH agent refused to use the key")]
    AgentRefused,
    #[error("the server refused the login")]
    Denied,
    #[error("it is not running")]
    Stopped,
    #[error("no answer in time")]
    Timeout,
    #[error("it failed")]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason}{}{detail}", if detail.is_empty() { "" } else { ": " })]
pub struct Failure {
    pub reason: Reason,
    pub detail: String,
}

/// The steps to the connection `id`, in the order they are crossed.
pub fn steps(catalog: &Catalog, id: &str) -> Result<Vec<Step>, ResolveError> {
    let route = catalog.route(id)?;
    let own_name = catalog.name(id);
    let mut steps: Vec<Step> = Vec::new();
    for (i, hop) in route.hops.iter().enumerate() {
        let outside = Route { hops: route.hops[..i].to_vec(), ..Default::default() };
        match hop {
            Hop::Ssh { alias } => {
                let mut chain: Vec<String> = catalog.chain(&route).into_iter().map(|h| h.alias).collect();
                if !chain.contains(alias) {
                    // A host that only the user's own configuration knows.
                    chain.push(alias.clone());
                }
                steps.extend(
                    chain
                        .into_iter()
                        .map(|alias| Step { name: catalog.alias_name(&alias), probe: Probe::Ssh { alias } }),
                );
            }
            Hop::Docker { context, container } => steps.push(Step {
                name: container.clone(),
                probe: Probe::State {
                    outside,
                    command: ["docker", "--context", context, "inspect", "-f", "{{.State.Running}}", container]
                        .map(String::from)
                        .into(),
                    wanted: "true",
                },
            }),
            Hop::Kube { cluster, pod } => steps.push(Step {
                name: pod.clone(),
                probe: Probe::State {
                    outside,
                    command: cluster.command(&["get", "pod", pod, "-o", "jsonpath={.status.phase}"]),
                    wanted: "Running",
                },
            }),
            Hop::Ssm { profile, instance } => {
                let filter = format!("Key=InstanceIds,Values={instance}");
                let mut command = profile.command(&["ssm", "describe-instance-information", "--filters", &filter]);
                let status = ["--query", "InstanceInformationList[0].PingStatus", "--output", "text"];
                command.extend(status.map(String::from));
                steps.push(Step { name: own_name.clone(), probe: Probe::State { outside, command, wanted: "Online" } });
            }
            Hop::Wsl { distribution, .. } => steps.push(Step {
                name: distribution.clone(),
                probe: Probe::Command {
                    route: Route { hops: route.hops[..=i].to_vec(), ..Default::default() },
                    command: vec!["true".into()],
                },
            }),
        }
    }
    if let Some(shell) = route.shell.as_ref().filter(|_| !route.hops.is_empty()) {
        steps.push(Step {
            name: own_name,
            probe: Probe::Command {
                route: Route { hops: route.hops.clone(), ..Default::default() },
                command: vec!["sh".into(), "-c".into(), format!("command -v {}", crate::quote::join(shell))],
            },
        });
    }
    Ok(steps)
}

/// Tests one step. The previous ones are crossed again, but not reported.
pub fn check(catalog: &Catalog, id: &str, step: &Step) -> Result<(), Failure> {
    let other = |detail: String| Failure { reason: Reason::Other, detail };
    let command = match &step.probe {
        // The chain of the whole route has the passwords of the hosts before this one.
        Probe::Ssh { alias } => catalog.route(id).map_err(|e| other(e.to_string())).and_then(|route| {
            let argv = ["ssh", "-v", "-T", alias, "exit"].map(String::from).to_vec();
            terminal::background_argv(catalog, &route, argv).map_err(|e| other(e.to_string()))
        }),
        Probe::State { outside: route, command, .. } | Probe::Command { route, command } => {
            terminal::background(catalog, route, command).map_err(|e| other(e.to_string()))
        }
    };
    let output = process::run(&mut command?, TIMEOUT).map_err(|e| other(e.to_string()))?;
    match &step.probe {
        _ if output.success() => match &step.probe {
            Probe::State { wanted, .. } if output.stdout.trim_ascii() != wanted.as_bytes() => {
                Err(Failure { reason: Reason::Stopped, detail: String::new() })
            }
            _ => Ok(()),
        },
        Probe::Ssh { .. } => Err(ssh_failure(&output.stderr, output.status.is_none())),
        _ => Err(Failure {
            reason: if output.status.is_none() { Reason::Timeout } else { Reason::Other },
            detail: last_message(&output.stderr),
        }),
    }
}

/// Reads the output of `ssh -v`. When it stopped, the last stage tells where.
fn ssh_failure(log: &str, timed_out: bool) -> Failure {
    #[derive(Clone, Copy)]
    enum Stage {
        Starting,
        Connecting,
        Handshake,
        Agent,
        Password,
        Session,
    }
    let mut stage = Stage::Starting;
    for line in log.lines() {
        stage = match line.trim_start_matches("debug1: ") {
            l if l.starts_with("Connecting to ") => Stage::Connecting,
            l if l.starts_with("Connection established") => Stage::Handshake,
            // The agent is asked right after this, before any other message.
            l if l.starts_with("SSH2_MSG_NEWKEYS received") => Stage::Agent,
            l if l.starts_with("Server accepts key") || l.starts_with("Offering public key") => Stage::Agent,
            "Next authentication method: password" | "Next authentication method: keyboard-interactive" => {
                Stage::Password
            }
            l if l.starts_with("Authenticated to ") => Stage::Session,
            _ => stage,
        };
    }
    let has = |texts: &[&str]| texts.iter().any(|t| log.contains(t));
    let reason = if has(&["Host key verification failed", "HOST IDENTIFICATION HAS CHANGED"]) {
        Reason::HostKey
    } else if has(&["Could not resolve hostname"]) {
        Reason::UnknownName
    } else if has(&["stdio forwarding failed"]) {
        // The previous step is fine, but it cannot reach this one.
        Reason::Unreachable
    } else if has(&["agent refused operation", "communication with agent failed"]) {
        Reason::AgentRefused
    } else if has(&["Permission denied", "Too many authentication failures"]) {
        if has(&["get_authentication_socket: No such file"]) { Reason::AgentMissing } else { Reason::Denied }
    } else {
        match stage {
            Stage::Connecting => Reason::Unreachable,
            Stage::Handshake => Reason::NoHandshake,
            Stage::Agent if timed_out => Reason::AgentSilent,
            Stage::Password | Stage::Session if timed_out => Reason::Timeout,
            _ => Reason::Other,
        }
    };
    // `ssh` had nothing to say yet: its last line would be about something else.
    Failure { reason, detail: if timed_out { String::new() } else { last_message(log) } }
}

fn last_message(log: &str) -> String {
    let mut lines = log
        .lines()
        .rev()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("debug") && !l.starts_with("OpenSSH"));
    // Behind a jump host the last line is a generic one, and the cause comes before it.
    let cause = lines.clone().find(|l| l.contains(": open failed: "));
    cause.or_else(|| lines.next()).unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_where_ssh_stopped() {
        let reason = |log: &str, timed_out| ssh_failure(log, timed_out).reason;
        let connecting = "debug1: Connecting to h [1.2.3.4] port 22.\n";
        let agent = format!("{connecting}debug1: Connection established.\ndebug1: SSH2_MSG_NEWKEYS received\n");
        assert_eq!(reason(connecting, true), Reason::Unreachable);
        assert_eq!(reason("Bad owner or permissions on x", false), Reason::Other);
        assert_eq!(reason(&format!("{connecting}debug1: Connection established.\n"), true), Reason::NoHandshake);
        assert_eq!(reason(&agent, true), Reason::AgentSilent);
        assert_eq!(reason(&format!("{agent}debug1: Server accepts key: x agent\n"), true), Reason::AgentSilent);
        let jump = format!("{agent}debug1: Authenticated to b\n{connecting}");
        assert_eq!(reason(&jump, true), Reason::Unreachable);
        let denied = ssh_failure(&format!("{agent}me@h: Permission denied (publickey).\r\n"), false);
        assert_eq!((denied.reason, denied.detail.as_str()), (Reason::Denied, "me@h: Permission denied (publickey)."));
    }
}
