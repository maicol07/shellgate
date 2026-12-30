//! How busy a system is, read from its own programs as long as someone looks.

use std::{sync::Arc, time::Duration};

use serde::Deserialize;

use crate::{
    catalog::{Catalog, Origin, Place, ResolveError},
    hop::{Hop, Route},
    live::{self, LiveError},
    operate::{Log, plain},
};

/// One connection for all the samples. It ends by itself when nobody reads it any more.
/// The second sample comes soon, because the processors need two.
const HOST: &str = "[ -r /proc/stat ] || { echo unsupported; exit 0; }\n\
    while head -n 1 /proc/stat && grep -E '^Mem(Total|Available):' /proc/meminfo && \
    echo \"load $(cat /proc/loadavg)\" && echo \"uptime $(cat /proc/uptime)\" && \
    echo \"disk $(df -Pk / | tail -n 1)\" && echo end; \
    do if [ -n \"$later\" ]; then sleep 2; else later=1; sleep 0.5 2>/dev/null || sleep 1; fi; done";

const UNSUPPORTED: ResolveError = ResolveError::UnsupportedOption("the metrics of this system");

/// One sample. What a system does not tell is `None`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metrics {
    /// A percentage: of the whole system for a host, of one core for a container.
    pub cpu: Option<f64>,
    pub memory: Option<Amount>,
    /// Of the root folder.
    pub disk: Option<Amount>,
    pub load: Option<String>,
    /// In seconds.
    pub uptime: Option<u64>,
    /// Received and sent.
    pub network: Option<String>,
    /// Read and written.
    pub blocks: Option<String>,
}

/// In bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Amount {
    pub used: u64,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Host,
    Docker,
    Pod,
}

/// How to measure a system.
#[derive(Debug)]
pub struct Meter {
    route: Route,
    command: Vec<String>,
    format: Format,
}

impl Catalog {
    pub fn meter(&self, id: &str) -> Result<Meter, ResolveError> {
        match self.place(id) {
            Some(Place::Pod { source, namespace, name }) => {
                self.route(id)?;
                let Origin::Kubernetes(route, mut cluster) = self.origin(&source)? else { return Err(UNSUPPORTED) };
                cluster.namespace = namespace.or(cluster.namespace);
                let command = cluster.command(&["top", "pod", "--no-headers", &name]);
                return Ok(Meter { route, command, format: Format::Pod });
            }
            // Docker only measures the containers of its own node: the sum would be wrong.
            Some(Place::Project { .. } | Place::Service { .. } | Place::Bucket { .. }) => return Err(UNSUPPORTED),
            _ => {}
        }
        if let Some((route, context, container)) = self.container_hop(id) {
            let command = ["docker", "--context", &context, "stats", "--format", "{{json .}}", &container];
            return Ok(Meter { route, command: command.map(String::from).into(), format: Format::Docker });
        }
        let route = Route { hops: self.route(id)?.hops, ..Default::default() };
        match route.hops.last() {
            Some(Hop::Ssh { .. } | Hop::Wsl { .. } | Hop::Ssm { .. }) => {
                Ok(Meter { route, command: ["sh", "-c", HOST].map(String::from).into(), format: Format::Host })
            }
            _ => Err(UNSUPPORTED),
        }
    }
}

impl Meter {
    /// Whether it needs AWS, Kubernetes or Docker, which are queried only when the user asks.
    pub fn is_on_request(&self) -> bool {
        self.format != Format::Host || self.route.hops.iter().any(|h| !matches!(h, Hop::Ssh { .. } | Hop::Wsl { .. }))
    }

    pub fn start(self, catalog: Arc<Catalog>) -> Result<Monitor, LiveError> {
        let feed = match self.format {
            Format::Pod => Feed::Poll { catalog, route: self.route, command: self.command },
            _ => Feed::Stream { log: Log::start(&catalog, &self.route, &self.command)?, seen: 0 },
        };
        Ok(Monitor { feed, parser: Parser::new(self.format) })
    }
}

enum Feed {
    Stream {
        log: Log,
        seen: usize,
    },
    /// `kubectl top` has no way to follow.
    Poll {
        catalog: Arc<Catalog>,
        route: Route,
        command: Vec<String>,
    },
}

/// Measures a system until this is dropped.
pub struct Monitor {
    feed: Feed,
    parser: Parser,
}

impl Monitor {
    /// The newest sample, if there is one since the last call. It can block; after an error there is nothing more.
    pub fn read(&mut self) -> Result<Option<Metrics>, LiveError> {
        match &mut self.feed {
            Feed::Stream { log, seen } => {
                // Read before the lines, or the last ones could be lost.
                let open = log.is_open();
                let (lines, count) = log.after(*seen);
                *seen = count;
                let mut newest = None;
                for line in lines {
                    newest = self.parser.read(&line)?.or(newest);
                }
                if newest.is_none() && !open {
                    return Err(LiveError::Failed(live::reason(&self.parser.unknown)));
                }
                Ok(newest)
            }
            Feed::Poll { catalog, route, command } => {
                let output = live::run(catalog, route, command)?;
                if !output.success() {
                    return Err(LiveError::Failed(live::reason(&output.stderr)));
                }
                self.parser.read(&plain(&String::from_utf8_lossy(&output.stdout)))
            }
        }
    }

    /// How long to wait before the next call.
    pub fn pause(&self) -> Duration {
        match self.feed {
            Feed::Stream { .. } => Duration::from_millis(150),
            // The metrics server itself has a new value every 15 seconds.
            Feed::Poll { .. } => Duration::from_secs(15),
        }
    }
}

struct Parser {
    format: Format,
    /// The sample whose lines are still arriving.
    draft: Metrics,
    memory: Option<u64>,
    /// Idle and total time of the processors at the last sample.
    times: Option<(u64, u64)>,
    /// The last lines that are not a measure: probably an error.
    unknown: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Stats {
    #[serde(rename = "CPUPerc")]
    cpu: String,
    mem_usage: String,
    #[serde(rename = "NetIO")]
    network: String,
    #[serde(rename = "BlockIO")]
    blocks: String,
}

impl Parser {
    fn new(format: Format) -> Self {
        Self { format, draft: Metrics::default(), memory: None, times: None, unknown: String::new() }
    }

    fn read(&mut self, line: &str) -> Result<Option<Metrics>, LiveError> {
        let sample = match self.format {
            Format::Host => return self.read_host(line),
            Format::Docker => serde_json::from_str(line).ok().map(|s: Stats| Metrics {
                cpu: s.cpu.strip_suffix('%').and_then(|c| c.parse().ok()),
                memory: amount(&s.mem_usage),
                // Dashes when the container is stopped.
                network: Some(s.network).filter(|n| !n.starts_with('-')),
                blocks: Some(s.blocks).filter(|b| !b.starts_with('-')),
                ..Default::default()
            }),
            Format::Pod => match line.split_whitespace().collect::<Vec<_>>()[..] {
                [_, cpu, memory] => Some(Metrics { cpu: cores(cpu), memory: amount(memory), ..Default::default() }),
                _ => None,
            },
        };
        if sample.is_none() && !line.trim().is_empty() {
            self.keep_unknown(line);
        }
        Ok(sample)
    }

    fn read_host(&mut self, line: &str) -> Result<Option<Metrics>, LiveError> {
        let mut words = line.split_whitespace();
        match words.next().unwrap_or_default() {
            "unsupported" => return Err(UNSUPPORTED.into()),
            "cpu" => {
                // The time of the guests, after the first eight, is already in that of the users.
                let times: Vec<u64> = words.take(8).filter_map(|w| w.parse().ok()).collect();
                let idle = times.iter().skip(3).take(2).sum::<u64>();
                let total = times.iter().sum::<u64>();
                if let Some((old_idle, old_total)) = self.times.replace((idle, total)) {
                    // The kernel can make the idle time go back a little.
                    let (idle, total) = (idle.saturating_sub(old_idle), total.saturating_sub(old_total));
                    self.draft.cpu = (total > 0).then(|| 100.0 * total.saturating_sub(idle) as f64 / total as f64);
                }
            }
            "MemTotal:" => self.memory = kilobytes(words.next()),
            "MemAvailable:" => {
                self.draft.memory = self
                    .memory
                    .zip(kilobytes(words.next()))
                    .map(|(total, free)| Amount { used: total.saturating_sub(free), total: Some(total) });
            }
            "load" => self.draft.load = Some(words.take(3).collect::<Vec<_>>().join("  ")).filter(|l| !l.is_empty()),
            "uptime" => self.draft.uptime = words.next().and_then(|w| w.split('.').next()?.parse().ok()),
            "disk" => {
                // From the end, because the name of the device can have spaces.
                let mut words = words.rev().skip(2);
                let (free, used) = (kilobytes(words.next()), kilobytes(words.next()));
                // Without the space kept for root, like the percentage of `df`.
                self.draft.disk =
                    used.zip(free).map(|(used, free)| Amount { used, total: Some(used.saturating_add(free)) });
            }
            "end" => return Ok(Some(std::mem::take(&mut self.draft))),
            "" => {}
            _ => self.keep_unknown(line),
        }
        Ok(None)
    }

    fn keep_unknown(&mut self, line: &str) {
        if self.unknown.len() > 4096 {
            self.unknown.clear();
        }
        self.unknown.extend([line, "\n"]);
    }
}

fn kilobytes(word: Option<&str>) -> Option<u64> {
    word?.parse::<u64>().ok()?.checked_mul(1024)
}

/// `12.5MiB / 1GiB`, or only the first.
fn amount(text: &str) -> Option<Amount> {
    let (used, total) = text.split_once('/').map_or((text, None), |(used, total)| (used, Some(total)));
    Some(Amount { used: bytes(used)?, total: total.and_then(bytes).filter(|t| *t > 0) })
}

/// The binary units of Docker (`MiB`) and Kubernetes (`Mi`).
fn bytes(text: &str) -> Option<u64> {
    let text = text.trim();
    let (number, unit) = text.split_at(text.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(text.len()));
    let power = match unit.trim_end_matches('B') {
        "" => 0,
        "Ki" => 1,
        "Mi" => 2,
        "Gi" => 3,
        "Ti" => 4,
        _ => return None,
    };
    Some((number.parse::<f64>().ok()? * 1024_f64.powi(power)) as u64)
}

/// `250m` is a quarter of a core.
fn cores(text: &str) -> Option<f64> {
    match text.strip_suffix('m') {
        Some(thousandths) => thousandths.parse::<f64>().ok().map(|n| n / 10.0),
        None => text.parse::<f64>().ok().map(|n| n * 100.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last(parser: &mut Parser, text: &str) -> Option<Metrics> {
        text.lines().filter_map(|l| parser.read(l).unwrap()).last()
    }

    #[test]
    fn measures_a_host() {
        let sample = |cpu: &str| {
            format!(
                "Welcome\ncpu  {cpu}\nMemTotal:  1000 kB\nMemAvailable:  400 kB\nload 0.10 0.20 0.30 1/99 7\n\
                 uptime 90061.55 1.0\ndisk my disk 100 30 60 34% /\nend"
            )
        };
        let mut parser = Parser::new(Format::Host);
        let first = last(&mut parser, &sample("100 0 100 700 100 0 0 0 50 0")).unwrap();
        assert_eq!(first.cpu, None, "it takes two samples");
        assert_eq!(first.memory, Some(Amount { used: 600 * 1024, total: Some(1000 * 1024) }));
        assert_eq!(first.disk, Some(Amount { used: 30 * 1024, total: Some(90 * 1024) }));
        assert_eq!((first.load.as_deref(), first.uptime), (Some("0.10  0.20  0.30"), Some(90061)));
        // 100 more, of which 75 idle or waiting for the disk.
        let second = last(&mut parser, &sample("120 0 105 770 105 0 0 0 60 0")).unwrap();
        assert_eq!(second.cpu, Some(25.0));
        assert_eq!(last(&mut parser, &sample("120 0 105 770 105 0 0 0 60 0")).unwrap().cpu, None, "no time has passed");
        assert_eq!(parser.unknown.lines().last(), Some("Welcome"));
        assert!(parser.read("unsupported").is_err());
    }

    #[test]
    fn measures_containers_and_pods() {
        let line =
            r#"{"BlockIO":"1MB / 2MB","CPUPerc":"150.5%","MemUsage":"1.5MiB / 2GiB","NetIO":"1kB / 0B","PIDs":"3"}"#;
        let mut docker = Parser::new(Format::Docker);
        let sample = last(&mut docker, &plain(&format!("\u{1b}[H{line}\u{1b}[K"))).unwrap();
        assert_eq!(sample.cpu, Some(150.5));
        assert_eq!(sample.memory, Some(Amount { used: 1536 * 1024, total: Some(2 << 30) }));
        assert_eq!(sample.network.as_deref(), Some("1kB / 0B"));
        let stopped = r#"{"BlockIO":"--","CPUPerc":"--","MemUsage":"-- / --","NetIO":"--"}"#;
        assert_eq!(last(&mut docker, stopped), Some(Metrics::default()));
        assert_eq!(last(&mut docker, "No such container: x"), None);
        assert_eq!(live::reason(&docker.unknown), "No such container: x");
        docker.read("Host key verification failed.").unwrap();
        docker.read("Connection closed by UNKNOWN port 65535").unwrap();
        assert_eq!(live::reason(&docker.unknown), "Host key verification failed.");

        let pod = last(&mut Parser::new(Format::Pod), "web-1   250m   64Mi").unwrap();
        assert_eq!((pod.cpu, pod.memory), (Some(25.0), Some(Amount { used: 64 << 20, total: None })));
    }
}
