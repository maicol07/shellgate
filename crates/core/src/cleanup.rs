//! Entries of the vault that probably lead nowhere. Nothing is deleted here.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::{TcpStream, ToSocketAddrs},
    thread,
    time::Duration,
};

use serde::Serialize;

use crate::{
    catalog::{Catalog, Item, Place, now},
    paths::{self, PathsError},
};

const ANSWER: Duration = Duration::from_secs(4);
/// A shorter silence may be a holiday, or a VPN that is off.
const LONG: u64 = 30 * 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    /// Its source no longer lists it, or lists what it is inside of.
    Gone,
    /// Leads to the same place as the connection with this name.
    Duplicate(String),
    /// Seconds since the Unix epoch of the first failed test, without a success after it.
    Silent(u64),
}

#[derive(Debug, Clone, Serialize)]
pub struct Stale {
    pub item: Item,
    pub why: Why,
}

impl Catalog {
    /// What the user may want to delete, as of the last refresh and the last [`Catalog::listen`].
    pub fn stale(&self) -> Vec<Stale> {
        let items: Vec<Item> = self.items().into_iter().filter(|i| self.entry(&i.id).is_ok()).collect();
        let gone = self.gone(&items);
        let silent = self.silent();
        let mut first: HashMap<String, &Item> = HashMap::new();
        let mut best: Vec<&Item> = items.iter().filter(|i| !gone.contains(&i.id)).collect();
        // The one to keep comes first.
        best.sort_by_cached_key(|i| (!self.is_used(&i.id), std::cmp::Reverse(i.last_used), i.id.clone()));
        let mut twins: HashMap<&str, String> = HashMap::new();
        for item in best {
            let Some(key) = self.destination(&item.id) else { continue };
            match first.get(&key) {
                // Both in use: the user has to change the connections that depend on them.
                Some(kept) if !self.is_used(&item.id) => drop(twins.insert(&item.id, kept.name.clone())),
                Some(_) => {}
                None => drop(first.insert(key, item)),
            }
        }
        let why = |item: &Item| {
            if gone.contains(&item.id) {
                return Some(Why::Gone);
            }
            let twin = twins.get(item.id.as_str()).map(|name| Why::Duplicate(name.clone()));
            let since = silent.get(&item.id).filter(|since| now().saturating_sub(**since) >= LONG);
            twin.or(since.map(|s| Why::Silent(*s)))
        };
        items.iter().filter_map(|i| Some(Stale { why: why(i)?, item: i.clone() })).collect()
    }

    fn gone(&self, items: &[Item]) -> HashSet<String> {
        let missing = |item: &Item| item.state.as_ref().is_some_and(|s| ["missing", "terminated"].contains(&&*s.text));
        let place = |item: &Item| self.place(&item.id);
        // With the credentials of another account every instance would look gone.
        let trusted: HashSet<String> = items
            .iter()
            .filter(|i| !missing(i))
            .filter_map(place)
            .filter(|p| matches!(p, Place::Instance { .. }))
            .map(|p| p.source().to_string())
            .collect();
        let gone: HashSet<&str> = items
            .iter()
            .filter(|i| missing(i))
            .filter(|i| match place(i) {
                Some(Place::Instance { source, .. }) => trusted.contains(&source),
                _ => true,
            })
            .map(|i| i.id.as_str())
            .collect();
        let inside =
            |id: &str| self.entry(id).is_ok_and(|e| self.parents(e, true).iter().any(|p| gone.contains(p.id.as_str())));
        items.iter().filter(|i| gone.contains(i.id.as_str()) || inside(&i.id)).map(|i| i.id.clone()).collect()
    }

    /// Tests the SSH servers that need no gateway, and remembers since when they are silent.
    pub fn listen(&self) -> Result<(), PathsError> {
        let direct: Vec<_> = self.direct_hosts();
        let mut answers: Vec<(&String, bool)> = Vec::new();
        for group in direct.chunks(32) {
            answers.extend(thread::scope(|scope| {
                let tests: Vec<_> =
                    group.iter().map(|(id, host, port)| (id, scope.spawn(|| is_listening(host, *port)))).collect();
                tests.into_iter().map(|(id, test)| (id, test.join().unwrap_or(false))).collect::<Vec<_>>()
            }));
        }
        // When nobody answers, the problem is this PC.
        if !answers.iter().any(|(_, answered)| *answered) {
            return Ok(());
        }
        let old = self.silent();
        let silent: BTreeMap<&String, u64> = answers
            .into_iter()
            .filter(|(_, answered)| !answered)
            .map(|(id, _)| (id, old.get(id).copied().unwrap_or_else(now)))
            .collect();
        paths::write_atomic(
            &self.workspace().state_dir()?.join("silent.json"),
            &serde_json::to_string(&silent).expect("a map of numbers serializes"),
        )
    }

    fn silent(&self) -> BTreeMap<String, u64> {
        let file = self.workspace().state_dir().map(|d| d.join("silent.json"));
        let text = file.ok().and_then(|f| std::fs::read(f).ok());
        text.and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
    }
}

fn is_listening(host: &str, port: u16) -> bool {
    let addresses = (host.trim_matches(['[', ']']), port).to_socket_addrs();
    addresses.is_ok_and(|mut a| a.any(|address| TcpStream::connect_timeout(&address, ANSWER).is_ok()))
}
