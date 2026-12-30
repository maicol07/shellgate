//! What exists right now on Docker, Kubernetes and AWS, read from their own programs.

use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    catalog::{Catalog, Origin, ResolveError},
    hop::{Cluster, Profile, Route},
    paths, process, quote, sso,
    terminal::{self, TerminalError},
};

/// Credentials may need an approval, and a large account many pages.
const TIMEOUT: Duration = Duration::from_secs(90);
/// Ends the output of each command of a batch, followed by its exit code.
const MARK: char = '\u{1e}';

#[derive(Debug, thiserror::Error)]
pub enum LiveError {
    #[error(transparent)]
    Resolve(#[from] ResolveError),
    #[error(transparent)]
    Terminal(#[from] TerminalError),
    #[error(transparent)]
    Paths(#[from] paths::PathsError),
    #[error("cannot start {program}: {source}")]
    Start { program: String, source: std::io::Error },
    #[error("no answer in time")]
    Timeout,
    #[error("nobody signed in to AWS in the browser")]
    SignIn,
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Failed(String),
    #[error("unexpected answer: {0}")]
    Malformed(#[from] serde_json::Error),
}

/// The last answer of a source, kept on this PC.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    /// Seconds since the Unix epoch.
    pub time: u64,
    pub instances: Vec<Instance>,
    pub pods: Vec<Pod>,
    pub containers: Vec<Container>,
    pub services: Vec<Service>,
    pub tasks: Vec<Task>,
    pub nodes: Vec<Node>,
    /// The names of the S3 buckets.
    pub buckets: Vec<String>,
    /// The sites behind each public address, or each `namespace/pod`. See [`crate::domains`].
    #[serde(skip)]
    pub domains: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Instance {
    pub id: String,
    pub name: Option<String>,
    pub state: String,
    pub r#type: String,
    pub image: String,
    /// `windows`, or nothing.
    pub platform: Option<String>,
    pub public_ip: Option<String>,
    pub private_ip: Option<String>,
    pub public_name: Option<String>,
    pub private_name: Option<String>,
    /// The usual user of the image it was made from.
    pub user: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pod {
    pub namespace: String,
    pub name: String,
    pub phase: String,
    pub node: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Container {
    pub name: String,
    pub state: String,
    pub image: String,
    /// The Compose project, or an empty text.
    pub project: String,
    /// The Swarm stack, or an empty text.
    pub stack: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all(deserialize = "PascalCase"))]
pub struct Service {
    #[serde(alias = "id", alias = "ID")]
    pub id: String,
    #[serde(alias = "name")]
    pub name: String,
    #[serde(alias = "mode")]
    pub mode: String,
    /// Running and wanted tasks, such as `1/2`.
    #[serde(alias = "replicas")]
    pub replicas: String,
    #[serde(alias = "image")]
    pub image: String,
    #[serde(default, alias = "stack")]
    pub stack: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all(deserialize = "PascalCase"))]
pub struct Task {
    #[serde(alias = "id", alias = "ID")]
    pub id: String,
    #[serde(alias = "name")]
    pub name: String,
    #[serde(alias = "node")]
    pub node: String,
    #[serde(alias = "CurrentState", alias = "state")]
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub hostname: String,
    pub address: String,
    /// The one that answered.
    pub this: bool,
}

impl Instance {
    pub fn is_running(&self) -> bool {
        self.state == "running"
    }

    pub fn addresses(&self) -> impl Iterator<Item = &String> {
        [&self.public_ip, &self.public_name, &self.private_ip, &self.private_name]
            .into_iter()
            .flatten()
            .filter(|a| !a.is_empty())
    }
}

impl Service {
    pub fn is_replicated(&self) -> bool {
        self.mode == "replicated"
    }

    /// Running and wanted tasks, without the limit that may follow: `2/2 (max 1 per node)`.
    pub fn counts(&self) -> &str {
        self.replicas.split(' ').next().unwrap_or_default()
    }

    pub fn is_healthy(&self) -> bool {
        self.counts().split_once('/').is_some_and(|(running, wanted)| running == wanted && running != "0")
    }

    /// The task that belongs to this service.
    pub fn owns(&self, task: &Task) -> bool {
        task.name.strip_prefix(&self.name).is_some_and(|rest| rest.starts_with('.') && !rest[1..].contains('.'))
    }
}

impl Task {
    /// The name that Swarm gives to the container.
    pub fn container(&self) -> String {
        format!("{}.{}", self.name, self.id)
    }

    pub fn is_running(&self) -> bool {
        self.state.starts_with("Running")
    }
}

/// Asks a source, and remembers the answer.
pub fn refresh(catalog: &Catalog, source: &str) -> Result<(), LiveError> {
    let mut snapshot = match catalog.origin(source)? {
        Origin::Aws(profile) => {
            sso::sign_in(catalog, &profile.name)?;
            let instances = instances(catalog, &profile)?;
            // Many users may not list them, or use none.
            let names = profile.command(&["s3api", "list-buckets", "--query", "Buckets[].Name", "--output", "json"]);
            let names = one(catalog, &Route::default(), &names).ok();
            let buckets = names.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
            Snapshot { instances, buckets, ..Default::default() }
        }
        Origin::Kubernetes(route, cluster) => {
            if route.hops.is_empty()
                && let Some(profile) = sso::cluster_profile(catalog, &cluster)
            {
                sso::sign_in(catalog, &profile)?;
            }
            Snapshot { pods: pods(catalog, &route, &cluster)?, ..Default::default() }
        }
        Origin::Docker(route, context) => docker(catalog, &route, &context)?,
    };
    snapshot.time = crate::catalog::now();
    let file = catalog.workspace().live_dir()?.join(format!("{source}.json"));
    Ok(paths::write_atomic(&file, &serde_json::to_string(&snapshot)?)?)
}

fn instances(catalog: &Catalog, profile: &Profile) -> Result<Vec<Instance>, LiveError> {
    let aws = |command: &[&str]| {
        let mut argv = profile.command(command);
        argv.extend(["--output".into(), "json".into()]);
        one(catalog, &Route::default(), &argv)
    };
    let query = "Reservations[].Instances[].{id:InstanceId,name:Tags[?Key=='Name']|[0].Value,state:State.Name,\
        type:InstanceType,image:ImageId,platform:Platform,public_ip:PublicIpAddress,private_ip:PrivateIpAddress,\
        public_name:PublicDnsName,private_name:PrivateDnsName}";
    let mut found: Vec<Instance> = serde_json::from_str(&aws(&["ec2", "describe-instances", "--query", query])?)?;
    let mut images: Vec<&str> = found.iter().map(|i| i.image.as_str()).filter(|i| !i.is_empty()).collect();
    images.sort_unstable();
    images.dedup();
    let mut users = std::collections::HashMap::new();
    // The limit of a filter. Asking by filter also skips the images that were deleted.
    for images in images.chunks(200) {
        let filter = format!("Name=image-id,Values={}", images.join(","));
        let command = ["ec2", "describe-images", "--filters", &filter, "--query", "Images[].[ImageId,Name]"];
        // Some users may list instances but not images: the names only improve the suggested user.
        let names =
            aws(&command).ok().and_then(|text| serde_json::from_str::<Vec<(String, Option<String>)>>(&text).ok());
        users.extend(
            names.unwrap_or_default().into_iter().map(|(id, name)| (id, image_user(&name.unwrap_or_default()))),
        );
    }
    for instance in &mut found {
        instance.user = users.get(&instance.image).copied().flatten().map(String::from);
    }
    Ok(found)
}

/// The user that the makers of the common images chose. The name of a custom image often says nothing.
fn image_user(image: &str) -> Option<&'static str> {
    let image = image.to_lowercase();
    let known = [("ubuntu", "ubuntu"), ("debian", "admin"), ("centos", "centos"), ("rocky", "rocky")];
    let amazon = ["amzn", "al2023", "rhel", "suse"].map(|name| (name, "ec2-user"));
    known.into_iter().chain(amazon).find(|(name, _)| image.contains(name)).map(|(_, user)| user)
}

fn pods(catalog: &Catalog, route: &Route, cluster: &Cluster) -> Result<Vec<Pod>, LiveError> {
    let columns = "jsonpath={range .items[*]}{.metadata.namespace}{\"\\t\"}{.metadata.name}{\"\\t\"}\
        {.status.phase}{\"\\t\"}{.spec.nodeName}{\"\\n\"}{end}";
    let text = one(catalog, route, &cluster.command(&["get", "pods", "-o", columns]))?;
    Ok(text.lines().filter_map(pod).collect())
}

fn pod(line: &str) -> Option<Pod> {
    let mut parts = line.split('\t').map(String::from);
    let (namespace, name, phase) = (parts.next()?, parts.next()?, parts.next()?);
    Some(Pod { namespace, name, phase, node: parts.next().filter(|n| !n.is_empty()) })
}

fn docker(catalog: &Catalog, route: &Route, context: &str) -> Result<Snapshot, LiveError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Swarm {
        #[serde(rename = "NodeID")]
        node_id: String,
        control_available: bool,
    }
    #[derive(Deserialize)]
    struct NodeRow {
        id: String,
        hostname: String,
        address: String,
    }
    let docker = |args: &[&str]| -> Vec<String> {
        ["docker", "--context", context].iter().chain(args).map(|a| a.to_string()).collect()
    };
    let container = r#"{"name":{{json .Names}},"state":{{json .State}},"image":{{json .Image}},"project":{{json (.Label "com.docker.compose.project")}},"stack":{{json (.Label "com.docker.stack.namespace")}}}"#;
    let json = "{{json .}}";
    let answers = batch(
        catalog,
        route,
        &[
            docker(&["ps", "--all", "--no-trunc", "--format", container]),
            docker(&["info", "--format", "{{json .Swarm}}"]),
            docker(&["service", "ls", "--format", json]),
            docker(&["node", "ls", "--quiet"]),
        ],
    )?;
    let text = |i: usize| answers.get(i).and_then(Option::as_deref).unwrap_or_default();
    let mut snapshot = Snapshot { containers: rows(text(0))?, ..Default::default() };
    let swarm: Option<Swarm> = serde_json::from_str(text(1)).ok();
    let Some(swarm) = swarm.filter(|s| s.control_available) else { return Ok(snapshot) };

    snapshot.services = rows(text(2))?;
    let nodes: Vec<&str> = text(3).lines().map(str::trim).filter(|n| !n.is_empty()).collect();
    let services: Vec<&str> = snapshot.services.iter().map(|s| s.id.as_str()).collect();
    let node = r#"{"id":{{json .ID}},"hostname":{{json .Description.Hostname}},"address":{{json .Status.Addr}}}"#;
    let mut commands = vec![docker(&[&["node", "inspect", "--format", node][..], &nodes].concat())];
    if !services.is_empty() {
        let running = ["service", "ps", "--no-trunc", "--filter", "desired-state=running", "--format", json];
        let stack = r#"{{json (index .Spec.Labels "com.docker.stack.namespace")}}"#;
        commands.push(docker(&[&running[..], &services].concat()));
        commands.push(docker(&[&["service", "inspect", "--format", stack][..], &services].concat()));
    }
    let answers = batch(catalog, route, &commands)?;
    let text = |i: usize| answers.get(i).and_then(Option::as_deref).unwrap_or_default();
    snapshot.nodes = rows::<NodeRow>(text(0))?
        .into_iter()
        .map(|n| Node { this: n.id == swarm.node_id, hostname: n.hostname, address: n.address })
        .collect();
    snapshot.tasks = rows(text(1))?;
    for (service, stack) in snapshot.services.iter_mut().zip(rows::<Option<String>>(text(2))?) {
        service.stack = stack.unwrap_or_default();
    }
    Ok(snapshot)
}

fn rows<T: DeserializeOwned>(text: &str) -> Result<Vec<T>, LiveError> {
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    Ok(lines.map(serde_json::from_str).collect::<Result<_, _>>()?)
}

pub(crate) fn one(catalog: &Catalog, route: &Route, command: &[String]) -> Result<String, LiveError> {
    Ok(batch(catalog, route, &[command.to_vec()])?.remove(0).unwrap_or_default())
}

/// How many times the user cancelled the refreshes.
static CANCELLED: AtomicU64 = AtomicU64::new(0);

/// Stops the refreshes that are running.
pub fn cancel_refreshes() {
    CANCELLED.fetch_add(1, Ordering::Relaxed);
}

/// Like [`run`], for what [`cancel_refreshes`] stops.
pub(crate) fn ask(
    catalog: &Catalog,
    route: &Route,
    command: &[String],
    timeout: Duration,
) -> Result<process::Output, LiveError> {
    let before = CANCELLED.load(Ordering::Relaxed);
    let is_cancelled = || CANCELLED.load(Ordering::Relaxed) != before;
    let mut command = terminal::background(catalog, route, command)?;
    let program = command.get_program().to_string_lossy().into_owned();
    let output = process::run_until(&mut command, timeout, is_cancelled);
    let output = output.map_err(|source| LiveError::Start { program, source })?;
    match output.status {
        Some(_) => Ok(output),
        None if is_cancelled() => Err(LiveError::Cancelled),
        None => Err(LiveError::Timeout),
    }
}

/// Runs commands in one connection. The first must succeed; the others give `None` when they fail.
fn batch(catalog: &Catalog, route: &Route, commands: &[Vec<String>]) -> Result<Vec<Option<String>>, LiveError> {
    if route.hops.is_empty() {
        let mut out = Vec::new();
        for command in commands {
            let output = ask(catalog, route, command, TIMEOUT)?;
            match output.success() {
                true => out.push(Some(String::from_utf8_lossy(&output.stdout).into_owned())),
                false if out.is_empty() => return Err(LiveError::Failed(reason(&output.stderr))),
                false => out.push(None),
            }
        }
        return Ok(out);
    }
    // `printf` reads the mark in octal. Later commands only explain why the first one failed.
    let script: Vec<String> = commands
        .iter()
        .enumerate()
        .map(|(i, c)| {
            format!("{}{}; printf '\\036%s\\036' $?", quote::join(c), if i > 0 { " 2>/dev/null" } else { "" })
        })
        .collect();
    let output = ask(catalog, route, &["sh".into(), "-c".into(), script.join("; ")], TIMEOUT)?;
    let text = String::from_utf8_lossy(&output.stdout);
    let out = split(&text);
    if out.len() != commands.len() || out[0].is_none() {
        return Err(LiveError::Failed(reason(&output.stderr)));
    }
    Ok(out)
}

fn split(text: &str) -> Vec<Option<String>> {
    let parts: Vec<&str> = text.split(MARK).collect();
    parts.as_chunks().0.iter().map(|[text, code]| (*code == "0").then(|| text.to_string())).collect()
}

/// Runs a command at the end of a route, without a terminal.
pub fn run(catalog: &Catalog, route: &Route, command: &[String]) -> Result<process::Output, LiveError> {
    let mut command = terminal::background(catalog, route, command)?;
    let program = command.get_program().to_string_lossy().into_owned();
    let output = process::run(&mut command, TIMEOUT).map_err(|source| LiveError::Start { program, source })?;
    if output.status.is_none() { Err(LiveError::Timeout) } else { Ok(output) }
}

/// The last line that says something.
pub fn reason(stderr: &str) -> String {
    let mut lines = stderr.lines().rev().map(str::trim).filter(|l| !l.is_empty());
    // Behind a jump host the last line is a generic one.
    let host_key = lines.clone().find(|l| l.starts_with("Host key verification failed"));
    host_key.or_else(|| lines.next()).unwrap_or("the command failed").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_answers_of_docker() {
        let answers = split("a\nb\n\u{1e}0\u{1e}\u{1e}1\u{1e}{}\u{1e}0\u{1e}");
        assert_eq!(answers, [Some("a\nb\n".into()), None, Some("{}".into())]);

        let services: Vec<Service> =
            rows(r#"{"ID":"s1","Image":"nginx","Mode":"replicated","Name":"shop_web","Ports":"","Replicas":"2/2"}"#)
                .unwrap();
        let tasks: Vec<Task> = rows(
            r#"{"CurrentState":"Running 2 hours ago","DesiredState":"Running","ID":"t1","Image":"x","Name":"shop_web.1","Node":"n2"}
               {"CurrentState":"Running 2 hours ago","ID":"t2","Name":"shop_web.x.1","Node":"n2"}"#,
        )
        .unwrap();
        assert!(services[0].is_healthy() && services[0].owns(&tasks[0]) && !services[0].owns(&tasks[1]));
        assert!(tasks[0].is_running() && tasks[0].container() == "shop_web.1.t1");
        let snapshot = Snapshot { services, tasks, ..Default::default() };
        let again: Snapshot = serde_json::from_str(&serde_json::to_string(&snapshot).unwrap()).unwrap();
        assert_eq!(again, snapshot);
    }

    #[test]
    fn reads_pods_and_images() {
        let found = pod("shop\tweb-1\tPending\t").unwrap();
        assert_eq!((found.name.as_str(), found.phase.as_str(), found.node), ("web-1", "Pending", None));
        assert!(pod("").is_none());
        assert_eq!(image_user("ubuntu/images/hvm-ssd/ubuntu-noble-24.04"), Some("ubuntu"));
        assert_eq!(image_user("al2023-ami-2023.6"), Some("ec2-user"));
        assert_eq!(image_user("backup of the CRM"), None);
    }
}
