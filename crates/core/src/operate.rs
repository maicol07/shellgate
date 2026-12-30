//! Actions on what [`crate::live`] finds, and their logs.

use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read},
    process::{Child, Stdio},
    sync::{Arc, Mutex},
};

use serde::Serialize;

use crate::{
    catalog::{Catalog, Origin, Place, ResolveError},
    hop::{Hop, Route},
    live::{self, LiveError},
    process, terminal,
};

const LOG_TAIL: &str = "200";
/// Lines kept of a log, so that a busy one does not fill the memory.
pub const LOG_LINES: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Start,
    Stop,
    Restart,
    /// Download the image again and replace the tasks.
    Update,
    /// Change the number of tasks. In a list, the present one.
    Scale(u32),
}

impl Action {
    /// Whether the system stops answering, even for a moment.
    pub fn interrupts(self) -> bool {
        !matches!(self, Self::Start)
    }
}

impl Catalog {
    pub(crate) fn actions(&self, place: &Place) -> Vec<Action> {
        let started = [Action::Restart, Action::Stop];
        let toggle = |running: bool| if running { started.to_vec() } else { vec![Action::Start] };
        match place {
            Place::Instance { .. } => match self.instance(place).map(|i| i.state.as_str()) {
                Some("running") => toggle(true),
                Some("stopped") => toggle(false),
                _ => Vec::new(),
            },
            // Swarm replaces what is stopped by hand.
            Place::Container { .. } => match self.container(place) {
                Some(c) if c.stack.is_empty() => toggle(c.state == "running"),
                _ => Vec::new(),
            },
            Place::Project { .. } => vec![Action::Start, Action::Restart, Action::Stop],
            Place::Service { .. } => match self.service(place) {
                Some(s) => {
                    let wanted = s.counts().split_once('/').and_then(|(_, n)| n.parse().ok());
                    let scale = wanted.filter(|_| s.is_replicated()).map(Action::Scale);
                    [Action::Restart, Action::Update].into_iter().chain(scale).collect()
                }
                None => Vec::new(),
            },
            Place::Pod { .. } | Place::Task { .. } | Place::Bucket { .. } => Vec::new(),
        }
    }

    /// Runs an action and waits for its end. The list changes at the next refresh.
    pub fn act(&self, id: &str, action: Action) -> Result<(), LiveError> {
        let unsupported = || ResolveError::UnsupportedOption("this action");
        let place = self.place(id).ok_or_else(unsupported)?;
        let word = match action {
            Action::Start => "start",
            Action::Stop => "stop",
            Action::Restart => "restart",
            Action::Update | Action::Scale(_) => "service",
        };
        let (route, command) = match (self.origin(place.source())?, &place) {
            (Origin::Aws(profile), Place::Instance { instance, .. }) => {
                let verb = match action {
                    Action::Start => "start-instances",
                    Action::Stop => "stop-instances",
                    Action::Restart => "reboot-instances",
                    _ => return Err(unsupported().into()),
                };
                (Route::default(), profile.command(&["ec2", verb, "--instance-ids", instance]))
            }
            (Origin::Docker(route, context), Place::Service { name, .. }) => {
                let count;
                let image;
                let update = ["service", "update", "--detach", "--quiet"];
                let rest = match action {
                    Action::Restart => vec!["--force", name],
                    Action::Update => {
                        image = self.service(&place).ok_or_else(unsupported)?.image.clone();
                        vec!["--with-registry-auth", "--image", checked(&image)?, name]
                    }
                    Action::Scale(n) => {
                        count = n.to_string();
                        vec!["--replicas", &count, name]
                    }
                    _ => return Err(unsupported().into()),
                };
                (route, docker(&context, &[&update[..], &rest].concat()))
            }
            (_, _) if word == "service" => return Err(unsupported().into()),
            (Origin::Docker(route, context), Place::Container { name, .. }) => (route, docker(&context, &[word, name])),
            (Origin::Docker(route, context), Place::Project { name, .. }) => {
                (route, docker(&context, &["compose", "--project-name", name, word]))
            }
            _ => return Err(unsupported().into()),
        };
        let output = live::run(self, &route, &command)?;
        if output.success() { Ok(()) } else { Err(LiveError::Failed(live::reason(&output.stderr))) }
    }

    /// The command that follows the log of a connection, and where to run it.
    pub fn log_command(&self, id: &str, unit: Option<&str>) -> Result<(Route, Vec<String>), ResolveError> {
        if let Some(place) = self.place(id).filter(|p| !matches!(p, Place::Instance { .. })) {
            if unit.is_some() {
                return Err(ResolveError::UnsupportedOption("a systemd unit of a container"));
            }
            let options = ["logs", "--follow", "--tail", LOG_TAIL];
            return Ok(match (self.origin(place.source())?, &place) {
                (Origin::Kubernetes(route, mut cluster), Place::Pod { namespace, name, .. }) => {
                    cluster.namespace = namespace.clone().or(cluster.namespace);
                    let command = ["logs", "--follow", "--tail=200", "--all-containers", name];
                    (route, cluster.command(&command))
                }
                (Origin::Docker(route, context), place) => {
                    let (before, name): (&[&str], &str) = match place {
                        Place::Container { name, .. } => (&[], name),
                        Place::Service { name, .. } => (&["service"], name),
                        // The manager collects the logs of all the nodes.
                        Place::Task { task, .. } => (&["service"], task),
                        Place::Project { name, .. } => {
                            let command = ["compose", "--ansi", "never", "--project-name", name];
                            return Ok((route, docker(&context, &[&command[..], &options].concat())));
                        }
                        _ => return Err(ResolveError::NoShell),
                    };
                    (route, docker(&context, &[before, &options, &[name]].concat()))
                }
                _ => return Err(ResolveError::NoShell),
            });
        }
        let mut route = self.route(id)?;
        route.shell = None;
        match route.hops.last() {
            Some(Hop::Ssh { .. } | Hop::Wsl { .. } | Hop::Ssm { .. }) => {}
            _ => return Err(ResolveError::UnsupportedOption("the log of this system")),
        }
        let mut command: Vec<String> =
            ["journalctl", "--follow", "--no-pager", "--output=short-iso", "--lines", LOG_TAIL]
                .map(String::from)
                .into();
        if let Some(unit) = unit {
            command.push(format!("--unit={}", checked(unit)?));
        }
        Ok((route, command))
    }

    /// The last lines of the log of a connection.
    pub fn last_log(&self, id: &str, unit: Option<&str>) -> Result<String, LiveError> {
        let (route, mut command) = self.log_command(id, unit)?;
        command.retain(|a| a != "--follow");
        let output = live::run(self, &route, &command)?;
        if !output.success() {
            return Err(LiveError::Failed(live::reason(&output.stderr)));
        }
        // Containers write on both.
        let text = String::from_utf8_lossy(&output.stdout) + output.stderr.as_str();
        Ok(text.lines().map(plain).collect::<Vec<_>>().join("\n"))
    }
}

fn checked(value: &str) -> Result<&str, ResolveError> {
    if crate::ssh_config::is_safe(value) { Ok(value) } else { Err(ResolveError::Unsafe("name")) }
}

fn docker(context: &str, rest: &[&str]) -> Vec<String> {
    ["docker", "--context", context].iter().chain(rest).map(|a| a.to_string()).collect()
}

/// The output of a command, which grows until this is dropped.
pub struct Log {
    child: Child,
    lines: Arc<Mutex<Lines>>,
}

#[derive(Default)]
struct Lines {
    last: VecDeque<Arc<str>>,
    /// Lines read so far, those already forgotten included.
    count: usize,
    open: usize,
}

impl Log {
    pub fn follow(catalog: &Catalog, id: &str, unit: Option<&str>) -> Result<Self, LiveError> {
        let (route, command) = catalog.log_command(id, unit)?;
        Self::start(catalog, &route, &command)
    }

    pub(crate) fn start(catalog: &Catalog, route: &Route, command: &[String]) -> Result<Self, LiveError> {
        let mut command = terminal::background(catalog, route, command)?;
        let program = command.get_program().to_string_lossy().into_owned();
        process::hide(&mut command);
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|source| LiveError::Start { program, source })?;
        let lines = Arc::new(Mutex::new(Lines { open: 2, ..Default::default() }));
        // Containers write on both.
        collect(child.stdout.take().expect("stdout is piped"), lines.clone());
        collect(child.stderr.take().expect("stderr is piped"), lines.clone());
        Ok(Self { child, lines })
    }

    /// The lines after the first `seen`, if still kept, and how many were read so far.
    pub fn after(&self, seen: usize) -> (Vec<Arc<str>>, usize) {
        let lines = self.lines.lock().expect("no reader panics");
        let new = (lines.count - seen).min(lines.last.len());
        (lines.last.iter().skip(lines.last.len() - new).cloned().collect(), lines.count)
    }

    pub fn is_open(&self) -> bool {
        self.lines.lock().expect("no reader panics").open > 0
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        process::stop_tree(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn collect(pipe: impl Read + Send + 'static, lines: Arc<Mutex<Lines>>) {
    std::thread::spawn(move || {
        let mut pipe = BufReader::new(pipe);
        let mut buffer = Vec::new();
        while pipe.read_until(b'\n', &mut buffer).is_ok_and(|n| n > 0) {
            let line = plain(&String::from_utf8_lossy(&buffer));
            buffer.clear();
            let mut lines = lines.lock().expect("no reader panics");
            if lines.last.len() == LOG_LINES {
                lines.last.pop_front();
            }
            lines.last.push_back(line.into());
            lines.count += 1;
        }
        lines.lock().expect("no reader panics").open -= 1;
    });
}

/// Removes colors and other terminal sequences.
pub fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.trim_end().chars();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => {
                if chars.next() == Some('[') {
                    // A sequence ends with a letter or a symbol from `@` on.
                    let _ = chars.find(|c| ('@'..='~').contains(c));
                }
            }
            '\t' => out.push_str("    "),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_log_lines() {
        assert_eq!(plain("\u{1b}[1;31mERR\u{1b}[0m a\tb\u{7}\r\n"), "ERR a    b");
    }
}
