//! Ports of other systems, reached through a port of this PC.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    process::{Child, Stdio},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, Place, ResolveError},
    edit::EditError,
    hop::{Cluster, Hop, Route},
    live, process, quote,
    terminal::{self, TerminalError},
};

/// A login may need an approval.
const START: Duration = Duration::from_secs(60);
const ASK: Duration = Duration::from_secs(30);
/// Enough for a port of this PC to answer.
const TOUCH: Duration = Duration::from_millis(250);
const POLL: Duration = Duration::from_millis(100);
/// The ports that the user keeps for each connection, in the vault. XPipe leaves this file as it is.
pub const PORTS: &str = "shellgate/ports.json";

#[derive(Debug, thiserror::Error)]
pub enum TunnelError {
    #[error(transparent)]
    Resolve(#[from] ResolveError),
    #[error(transparent)]
    Terminal(#[from] TerminalError),
    #[error("port {0} of this PC is already in use")]
    InUse(u16),
    #[error("port {0} is not published, and nothing here can reach it")]
    NotPublished(u16),
    #[error("a tunnel cannot cross these systems yet")]
    Unsupported,
    #[error("no answer in time")]
    Timeout,
    #[error("{0}")]
    Failed(String),
    #[error("cannot start the tunnel: {0}")]
    Start(#[from] std::io::Error),
}

/// A port of a connection that the vault remembers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub number: u16,
    /// The name of the service of XPipe that describes it.
    pub service: Option<String>,
}

/// An open way to a port. It closes when dropped.
pub struct Tunnel {
    /// The port of this PC.
    pub local: u16,
    /// Nothing runs when the port is already reachable from here.
    processes: Vec<Process>,
}

struct Process {
    child: Child,
    stdout: process::Reader,
    stderr: process::Reader,
    /// Ends the child even if this program crashes.
    #[cfg(windows)]
    _job: Option<win32job::Job>,
}

impl Process {
    fn start(catalog: &Catalog, route: &Route, argv: Vec<String>) -> Result<Self, TunnelError> {
        let mut command = terminal::background_argv(catalog, route, argv)?;
        process::hide(&mut command);
        #[cfg(windows)]
        command.stdin(Stdio::null());
        // `child` keeps the other end of this pipe: see [`process::supervised`].
        #[cfg(not(windows))]
        let mut command = process::supervised(&command);
        #[cfg(not(windows))]
        command.stdin(Stdio::piped());
        let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        Ok(Self {
            stdout: process::collect(child.stdout.take().expect("stdout is piped")),
            stderr: process::collect(child.stderr.take().expect("stderr is piped")),
            #[cfg(windows)]
            _job: job(&child),
            child,
        })
    }

    /// Waits until `ready` finds what it needs in the output, as long as the process goes on.
    fn wait<T>(&mut self, ready: impl Fn(&str) -> Option<T>) -> Result<T, TunnelError> {
        let start = Instant::now();
        loop {
            let output = String::from_utf8_lossy(&self.stdout.1.lock().expect("no reader panics")).into_owned();
            if let Some(found) = ready(&output) {
                return Ok(found);
            }
            if self.child.try_wait()?.is_some() {
                // With a terminal, the errors are in the output.
                let reason = [process::finish(&self.stdout), process::finish(&self.stderr)].concat();
                return Err(TunnelError::Failed(live::reason(&String::from_utf8_lossy(&reason))));
            }
            if start.elapsed() > START {
                return Err(TunnelError::Timeout);
            }
            std::thread::sleep(POLL);
        }
    }
}

/// Starts `kubectl` on an SSH host. It chooses the port there by itself: another user of the host could already be
/// listening on one that we chose.
fn far_kubectl(
    catalog: &Catalog,
    alias: &str,
    cluster: &Cluster,
    pod: &str,
    port: u16,
) -> Result<(Process, u16), TunnelError> {
    let kubectl =
        cluster.command(&["port-forward", "--address", "127.0.0.1", &format!("pod/{pod}"), &format!(":{port}")]);
    let route = Route { hops: vec![Hop::Ssh { alias: alias.into() }], ..Default::default() };
    // With a terminal, `kubectl` ends there when the connection ends here.
    let mut argv = ["ssh", "-tt", alias, "--"].map(String::from).to_vec();
    argv.push(quote::join(&kubectl));
    let mut process = Process::start(catalog, &route, argv)?;
    let port = process.wait(listening_port)?;
    Ok((process, port))
}

fn listening_port(output: &str) -> Option<u16> {
    output.lines().find_map(|l| l.trim().strip_prefix("Forwarding from 127.0.0.1:")?.split_once(" -> ")?.0.parse().ok())
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.child.try_wait().is_ok_and(|status| status.is_none()) {
            process::stop_tree(self.child.id());
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Tunnel {
    /// Reaches `port` of a connection, from `local` or from a free port similar to it.
    pub fn open(catalog: &Catalog, id: &str, port: u16, local: Option<u16>) -> Result<Self, TunnelError> {
        let way = way(catalog, id, port)?;
        if let Way::Here(here) = way {
            return Ok(Self { local: here, processes: Vec::new() });
        }
        let local = match local {
            Some(wanted) if !is_free(wanted) => return Err(TunnelError::InUse(wanted)),
            Some(wanted) => wanted,
            None if is_free(port) => port,
            None => TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port(),
        };
        let mut processes = Vec::new();
        let way = match way {
            Way::FarPod { alias, cluster, pod, port } => {
                let (kubectl, port) = far_kubectl(catalog, &alias, &cluster, &pod, port)?;
                processes.push(kubectl);
                Way::Ssh { alias, target: "127.0.0.1".into(), port }
            }
            way => way,
        };
        let (route, argv) = way.command(local);
        let mut process = Process::start(catalog, &route, argv)?;
        process.wait(|_| answers(local).then_some(()))?;
        processes.push(process);
        Ok(Self { local, processes })
    }

    pub fn is_open(&mut self) -> bool {
        self.processes.iter_mut().all(|p| p.child.try_wait().is_ok_and(|status| status.is_none()))
    }

    /// Whether the port was reachable without a tunnel.
    pub fn is_direct(&self) -> bool {
        self.processes.is_empty()
    }
}

/// The address to open in a browser, guessed from the port of the service.
pub fn page(port: u16, local: u16) -> String {
    let scheme = if port % 1000 == 443 { "https" } else { "http" };
    format!("{scheme}://localhost:{local}")
}

/// The address to open in a browser, if a site answers at the port `local` of this PC.
pub fn web_page(port: u16, local: u16) -> Option<String> {
    let mut stream = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, local)), TOUCH).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    stream.write_all(b"HEAD / HTTP/1.0\r\nHost: localhost\r\n\r\n").ok()?;
    let mut start = [0; 5];
    stream.read_exact(&mut start).ok()?;
    // The first byte is how TLS refuses a request that is not encrypted.
    match start {
        [0x15, ..] => Some(format!("https://localhost:{local}")),
        _ => (&start == b"HTTP/").then(|| page(port, local)),
    }
}

#[cfg(windows)]
fn job(child: &Child) -> Option<win32job::Job> {
    use std::os::windows::io::AsRawHandle;
    let job =
        win32job::Job::create_with_limit_info(win32job::ExtendedLimitInfo::new().limit_kill_on_job_close()).ok()?;
    job.assign_process(child.as_raw_handle() as isize).ok()?;
    Some(job)
}

fn answers(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), TOUCH).is_ok()
}

/// Windows lets two programs use the same port on different addresses, and one would hide the other.
fn is_free(port: u16) -> bool {
    !answers(port) && TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

#[derive(Debug, PartialEq, Eq)]
enum Way {
    /// A port of this PC, with nothing to start.
    Here(u16),
    /// What an SSH host reaches at this address.
    Ssh {
        alias: String,
        target: String,
        port: u16,
    },
    Pod {
        cluster: Cluster,
        pod: String,
        port: u16,
    },
    /// Through an SSH host that has `kubectl`.
    FarPod {
        alias: String,
        cluster: Cluster,
        pod: String,
        port: u16,
    },
    Ssm {
        hop: Hop,
        port: u16,
    },
}

impl Way {
    fn command(self, local: u16) -> (Route, Vec<String>) {
        match self {
            Way::Here(_) | Way::FarPod { .. } => unreachable!("handled before"),
            Way::Ssh { alias, target, port } => {
                let forward = format!("127.0.0.1:{local}:{target}:{port}");
                let argv = ["ssh", "-N", "-T", "-o", "ExitOnForwardFailure=yes", "-L", &forward, &alias];
                let argv = argv.map(String::from).to_vec();
                (Route { hops: vec![Hop::Ssh { alias }], ..Default::default() }, argv)
            }
            Way::Pod { cluster, pod, port } => {
                let (pod, ports) = (format!("pod/{pod}"), format!("{local}:{port}"));
                (Route::default(), cluster.command(&["port-forward", "--address", "127.0.0.1", &pod, &ports]))
            }
            Way::Ssm { hop, port } => {
                let Hop::Ssm { profile, instance } = &hop else { unreachable!("built from this hop") };
                let ports = json!({ "portNumber": [port.to_string()], "localPortNumber": [local.to_string()] });
                let argv = profile.command(&[
                    "ssm",
                    "start-session",
                    "--target",
                    instance,
                    "--document-name",
                    "AWS-StartPortForwardingSession",
                    "--parameters",
                    &ports.to_string(),
                ]);
                (Route { hops: vec![hop], ..Default::default() }, argv)
            }
        }
    }
}

fn way(catalog: &Catalog, id: &str, port: u16) -> Result<Way, TunnelError> {
    let place = catalog.place(id);
    if let Some(Place::Service { source, name }) = &place {
        let crate::catalog::Origin::Docker(route, context) = catalog.origin(source)? else {
            return Err(TunnelError::Unsupported);
        };
        let format = "{{json .Endpoint.Ports}}";
        let argv = ["docker", "--context", &context, "service", "inspect", "--format", format, "--", name];
        let published = published_service(&ask(catalog, &route, &argv)?, port);
        // The ingress network answers on every node, the manager included.
        return behind(&route.hops, "127.0.0.1".into(), published.ok_or(TunnelError::NotPublished(port))?);
    }
    if let Some((route, context, name)) = catalog.container_hop(id) {
        let (target, port) = match published(&network(catalog, &route, &context, &name)?, port) {
            Some((target, published)) => (target, published),
            // An SSH host reaches the networks of its containers.
            None => match address(&network(catalog, &route, &context, &name)?) {
                Some(address) if matches!(route.hops.as_slice(), [Hop::Ssh { .. }]) => (address, port),
                _ => return Err(TunnelError::NotPublished(port)),
            },
        };
        return behind(&route.hops, target, port);
    }
    let mut hops = catalog.route(id)?.hops;
    match hops.pop() {
        Some(Hop::Kube { cluster, pod }) => match hops.as_slice() {
            [] => Ok(Way::Pod { cluster, pod, port }),
            [Hop::Ssh { alias }] => Ok(Way::FarPod { alias: alias.clone(), cluster, pod, port }),
            _ => Err(TunnelError::Unsupported),
        },
        Some(hop @ Hop::Ssm { .. }) if hops.is_empty() => Ok(Way::Ssm { hop, port }),
        last => {
            hops.extend(last);
            behind(&hops, "localhost".into(), port)
        }
    }
}

/// The way to an address as seen from the end of `hops`.
fn behind(hops: &[Hop], target: String, port: u16) -> Result<Way, TunnelError> {
    match hops {
        // Windows shows the ports of WSL as its own.
        [] | [Hop::Wsl { .. }] => Ok(Way::Here(port)),
        [Hop::Ssh { alias }] => Ok(Way::Ssh { alias: alias.clone(), target, port }),
        _ => Err(TunnelError::Unsupported),
    }
}

fn ask(catalog: &Catalog, route: &Route, argv: &[&str]) -> Result<Value, TunnelError> {
    let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
    let output = process::run(&mut terminal::background(catalog, route, &argv)?, ASK)?;
    match output.status {
        None => Err(TunnelError::Timeout),
        Some(status) if !status.success() => Err(TunnelError::Failed(live::reason(&output.stderr))),
        Some(_) => serde_json::from_slice(&output.stdout).map_err(|e| TunnelError::Failed(e.to_string())),
    }
}

fn network(catalog: &Catalog, route: &Route, context: &str, name: &str) -> Result<Value, TunnelError> {
    let format = r#"{"ports":{{json .NetworkSettings.Ports}},"networks":{{json .NetworkSettings.Networks}},"exposed":{{json .Config.ExposedPorts}}}"#;
    ask(catalog, route, &["docker", "--context", context, "inspect", "--type", "container", "--format", format, name])
}

/// Where the host of a container answers for one of its ports.
fn published(network: &Value, port: u16) -> Option<(String, u16)> {
    let binding = network["ports"][format!("{port}/tcp")].as_array()?.first()?;
    let host = binding["HostPort"].as_str()?.parse().ok()?;
    let address: Option<IpAddr> = binding["HostIp"].as_str().and_then(|ip| ip.parse().ok());
    let address = address.filter(|a| a.is_ipv4() && !a.is_unspecified()).unwrap_or(Ipv4Addr::LOCALHOST.into());
    Some((address.to_string(), host))
}

fn address(network: &Value) -> Option<String> {
    let mut networks = network["networks"].as_object()?.values();
    networks.find_map(|n| Some(n["IPAddress"].as_str()?.parse::<Ipv4Addr>().ok()?.to_string()))
}

fn published_service(ports: &Value, port: u16) -> Option<u16> {
    let mut ports = ports.as_array()?.iter();
    let found = ports.find(|p| p["TargetPort"].as_u64() == Some(port.into()) && p["Protocol"] == "tcp")?;
    found["PublishedPort"].as_u64()?.try_into().ok().filter(|p| *p != 0)
}

/// The ports that a container or a service declares, to choose from.
pub fn declared_ports(catalog: &Catalog, id: &str) -> Result<BTreeSet<u16>, TunnelError> {
    if let Some(Place::Service { source, name }) = catalog.place(id)
        && let crate::catalog::Origin::Docker(route, context) = catalog.origin(&source)?
    {
        let format = "{{json .Endpoint.Ports}}";
        let argv = ["docker", "--context", &context, "service", "inspect", "--format", format, "--", &name];
        let ports = ask(catalog, &route, &argv)?;
        let targets = ports.as_array().into_iter().flatten().filter_map(|p| p["TargetPort"].as_u64()?.try_into().ok());
        return Ok(targets.collect());
    }
    let Some((route, context, name)) = catalog.container_hop(id) else { return Ok(BTreeSet::new()) };
    Ok(declared(&network(catalog, &route, &context, &name)?))
}

fn declared(network: &Value) -> BTreeSet<u16> {
    let names =
        [&network["ports"], &network["exposed"]].into_iter().filter_map(Value::as_object).flat_map(|p| p.keys());
    names.filter_map(|name| name.strip_suffix("/tcp")?.parse().ok()).collect()
}

/// The ports in a vault, by id of the connection.
pub fn saved(vault: &Path) -> BTreeMap<String, BTreeSet<u16>> {
    let file = std::fs::read(vault.join(PORTS)).ok();
    let ports: BTreeMap<String, Value> = file.and_then(|f| serde_json::from_slice(&f).ok()).unwrap_or_default();
    let numbers = |ports: &Value| ports.as_object().into_iter().flatten().filter_map(|(p, _)| p.parse().ok()).collect();
    ports.into_iter().map(|(id, ports)| (id, numbers(&ports))).collect()
}

impl Catalog {
    /// The ports to offer for a connection: those saved by Shellgate and the services of XPipe.
    pub fn ports(&self, id: &str) -> Vec<Port> {
        let services = self.services(id).into_iter().map(|s| s.draft);
        let mut ports: Vec<Port> = services.map(|s| Port { number: s.port, service: Some(s.name) }).collect();
        ports.dedup_by_key(|p| p.number);
        for number in self.link_vault(id).and_then(|v| v.ports.get(id)).into_iter().flatten() {
            if ports.iter().all(|p| p.number != *number) {
                ports.push(Port { number: *number, service: None });
            }
        }
        ports.sort_by_key(|p| p.number);
        ports
    }

    /// Keeps a port of a connection on every device, or forgets it.
    pub fn save_port(&self, id: &str, port: u16, keep: bool) -> Result<(), EditError> {
        let vault = self.link_vault(id).filter(|v| v.writable).ok_or(EditError::ReadOnly)?;
        crate::edit::update_extra(&vault.dir, PORTS, |file| {
            let ports = file.entry(id).or_insert_with(|| json!({}));
            if !ports.is_object() {
                *ports = json!({});
            }
            let ports = ports.as_object_mut().expect("just made an object");
            match keep {
                true => drop(ports.entry(port.to_string()).or_insert_with(|| json!({}))),
                false => drop(ports.remove(&port.to_string())),
            }
            if ports.is_empty() {
                file.remove(id);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_answers_of_docker() {
        let network = json!({
            "ports": {"80/tcp": [{"HostIp": "0.0.0.0", "HostPort": "8080"}], "90/tcp": [{"HostIp": "10.0.0.5", "HostPort": "9090"}], "53/udp": null},
            "networks": {"none": {"IPAddress": ""}, "app": {"IPAddress": "172.18.0.3"}},
            "exposed": {"80/tcp": {}, "6379/tcp": {}},
        });
        assert_eq!(published(&network, 80), Some(("127.0.0.1".into(), 8080)));
        assert_eq!(published(&network, 90), Some(("10.0.0.5".into(), 9090)));
        assert_eq!(published(&network, 6379), None);
        assert_eq!(address(&network).as_deref(), Some("172.18.0.3"));
        assert_eq!(declared(&network), BTreeSet::from([80, 90, 6379]));
        let service = json!([{"Protocol": "tcp", "TargetPort": 80, "PublishedPort": 30080}]);
        assert_eq!((published_service(&service, 80), published_service(&service, 81)), (Some(30080), None));
        assert_eq!(published_service(&Value::Null, 80), None);
    }

    #[test]
    fn listens_only_on_this_pc() {
        let ssh = Way::Ssh { alias: "web".into(), target: "localhost".into(), port: 80 };
        let expected = "ssh -N -T -o ExitOnForwardFailure=yes -L 127.0.0.1:8080:localhost:80 web";
        assert_eq!(ssh.command(8080).1.join(" "), expected);
        let cluster = Cluster { config: None, context: "k".into(), namespace: Some("n".into()) };
        let pod = Way::Pod { cluster, pod: "p".into(), port: 80 };
        let command = pod.command(8080).1.join(" ");
        assert!(command.ends_with("port-forward --address 127.0.0.1 pod/p 8080:80"), "{command}");
        assert_eq!(listening_port("x\r\nForwarding from 127.0.0.1:4321 -> 80\r\n"), Some(4321));
        assert_eq!(listening_port("Forwarding from 127.0.0.1:43"), None);
    }

    #[test]
    fn tells_sites_from_other_services() {
        let answer = |bytes: &'static [u8]| {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let local = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let mut stream = listener.accept().unwrap().0;
                let _ = stream.read(&mut [0; 64]);
                stream.write_all(bytes).unwrap();
            });
            let page = web_page(80, local).map(|p| p.replace(&local.to_string(), "N"));
            server.join().unwrap();
            page
        };
        assert_eq!(answer(b"HTTP/1.0 200 OK\r\n").as_deref(), Some("http://localhost:N"));
        assert_eq!(answer(b"\x15\x03\x01\x00\x02\x02\x46").as_deref(), Some("https://localhost:N"));
        assert_eq!((answer(b"SSH-2.0-x\r\n"), answer(b"")), (None, None));
    }

    #[test]
    fn notices_a_port_in_use() {
        for address in ["127.0.0.1:0", "0.0.0.0:0"] {
            let listener = TcpListener::bind(address).unwrap();
            assert!(!is_free(listener.local_addr().unwrap().port()), "{address}");
        }
    }
}
