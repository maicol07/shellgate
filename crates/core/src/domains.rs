//! The sites behind the systems: which names lead to an address, and which to a pod.
//!
//! They are read after a refresh, on their own: an account may have hundreds of zones.

use std::{collections::BTreeMap, net::IpAddr, path::Path};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    catalog::{Catalog, Origin, now},
    hop::{Cluster, Profile, Route},
    live,
    logo::is_public_name,
    paths::{self, PathsError},
};

/// Without the parentheses `!` would be about `Config`, and no zone would remain.
const ZONES: &str = "HostedZones[?!(Config.PrivateZone)].Id";
const RECORDS: &str =
    "ResourceRecordSets[?Type=='A' || Type=='AAAA' || Type=='CNAME'].{name:Name,values:ResourceRecords[].Value}";
/// Route 53 accepts five requests a second.
const AT_ONCE: usize = 6;
/// The records of an account change little, and are many.
const RECORDS_KEPT: u64 = 24 * 60 * 60;
/// After a longer time the credentials may be gone, and nobody expects a sign-in.
const JUST_REFRESHED: u64 = 10 * 60;

/// What was found for a source, kept on this PC beside its last answer.
#[derive(Default, Serialize, Deserialize)]
struct Found {
    time: u64,
    domains: BTreeMap<String, String>,
}

fn read(dir: &Path, source: &str) -> Found {
    let text = std::fs::read(dir.join(format!("{source}.domains"))).ok();
    text.and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
}

pub(crate) fn load(dir: &Path, source: &str) -> BTreeMap<String, String> {
    read(dir, source).domains
}

/// Reads the names of the sources that have just answered. Says whether something changed.
pub(crate) fn refresh(catalog: &Catalog) -> Result<bool, PathsError> {
    let dir = catalog.workspace().live_dir()?;
    let sources = catalog.sources();
    let is_fresh = |time: u64| now().saturating_sub(time) <= JUST_REFRESHED;
    let sources = sources.iter().filter(|(source, _)| catalog.refreshed(source).is_some_and(is_fresh));
    std::thread::scope(|scope| {
        let work: Vec<_> = sources.map(|(source, _)| scope.spawn(|| refresh_one(catalog, &dir, source))).collect();
        work.into_iter().try_fold(false, |changed, work| Ok(work.join().expect("a source does not panic")? || changed))
    })
}

fn refresh_one(catalog: &Catalog, dir: &Path, source: &str) -> Result<bool, PathsError> {
    let old = read(dir, source);
    let domains = match catalog.origin(source) {
        Ok(Origin::Aws(profile)) if now().saturating_sub(old.time) > RECORDS_KEPT => route53(catalog, &profile),
        Ok(Origin::Kubernetes(route, cluster)) => routes(catalog, &route, &cluster),
        _ => None,
    };
    let Some(domains) = domains else { return Ok(false) };
    let has_changed = domains != old.domains;
    let text = serde_json::to_string(&Found { time: now(), domains }).expect("names are valid JSON");
    paths::write_atomic(&dir.join(format!("{source}.domains")), &text)?;
    Ok(has_changed)
}

#[derive(Deserialize)]
struct Record {
    name: String,
    /// Nothing for an alias, such as that of a load balancer.
    values: Option<Vec<String>>,
}

/// The names of the public addresses. Many users may not read them, and they are only for the logos and the search.
fn route53(catalog: &Catalog, profile: &Profile) -> Option<BTreeMap<String, String>> {
    fn ask<T: DeserializeOwned>(catalog: &Catalog, profile: &Profile, command: &[&str]) -> Option<T> {
        let mut argv = profile.command(command);
        argv.extend(["--output".into(), "json".into()]);
        serde_json::from_str(&live::one(catalog, &Route::default(), &argv).ok()?).ok()
    }
    let zones: Vec<String> = ask(catalog, profile, &["route53", "list-hosted-zones", "--query", ZONES])?;
    let mut records = Vec::new();
    for zones in zones.chunks(AT_ONCE) {
        std::thread::scope(|scope| {
            let read = |zone: &str| {
                let command = ["route53", "list-resource-record-sets", "--hosted-zone-id", zone, "--query", RECORDS];
                ask::<Vec<Record>>(catalog, profile, &command).unwrap_or_default()
            };
            let all: Vec<_> = zones.iter().map(|zone| scope.spawn(move || read(zone))).collect();
            records.extend(all.into_iter().flat_map(|t| t.join().expect("reading a zone does not panic")));
        });
    }
    Some(names(records.into_iter()))
}

fn names(records: impl Iterator<Item = Record>) -> BTreeMap<String, String> {
    let is_public = |address: &str| match address.parse() {
        // Many networks have the same private addresses.
        Ok(IpAddr::V4(ip)) => !(ip.is_private() || ip.is_loopback() || ip.is_link_local()),
        Ok(IpAddr::V6(ip)) => !(ip.is_unique_local() || ip.is_loopback() || ip.is_unicast_link_local()),
        Err(_) => true,
    };
    let mut found = BTreeMap::new();
    for record in records {
        for value in record.values.unwrap_or_default() {
            let address = value.trim_end_matches('.');
            if is_public(address) {
                prefer(&mut found, address.into(), record.name.trim_end_matches('.'));
            }
        }
    }
    found
}

/// Of many sites the one with the shortest name, which is usually the main one.
fn prefer(sites: &mut BTreeMap<String, String>, key: String, site: &str) {
    let is_better = |old: &String| (site.len(), site) < (old.len(), old);
    if is_public_name(site) && sites.get(&key).is_none_or(is_better) {
        sites.insert(key, site.into());
    }
}

/// The names of the pods, through an Ingress or a route of the Gateway API, which not all clusters have.
fn routes(catalog: &Catalog, route: &Route, cluster: &Cluster) -> Option<BTreeMap<String, String>> {
    let read = |kinds: &str| {
        let text = live::one(catalog, route, &cluster.command(&["get", kinds, "-o", "json"])).ok()?;
        Some(list(&serde_json::from_str::<Value>(&text).ok()?["items"]))
    };
    let mut all = read("ingress,endpoints")?;
    all.extend(read("httproutes.gateway.networking.k8s.io").unwrap_or_default());
    Some(sites(&all))
}

fn list(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

/// The site of each `namespace/pod`: a route leads to a service, and its endpoints to the pods.
fn sites(all: &[Value]) -> BTreeMap<String, String> {
    let of = |kind: &'static str| all.iter().filter(move |i| i["kind"] == kind);
    let name = |i: &Value| {
        let part = |key: &str| i["metadata"][key].as_str().unwrap_or_default().to_string();
        (part("namespace"), part("name"))
    };
    let mut services = BTreeMap::new();
    for ingress in of("Ingress") {
        for rule in list(&ingress["spec"]["rules"]) {
            for path in list(&rule["http"]["paths"]) {
                if let (Some(host), Some(service)) =
                    (rule["host"].as_str(), path["backend"]["service"]["name"].as_str())
                {
                    prefer(&mut services, format!("{}/{service}", name(ingress).0), host);
                }
            }
        }
    }
    for route in of("HTTPRoute") {
        let backends = list(&route["spec"]["rules"]).into_iter().flat_map(|r| list(&r["backendRefs"]));
        for backend in backends.filter(|b| b["kind"].as_str().is_none_or(|k| k == "Service")) {
            let own = name(route).0;
            let namespace = backend["namespace"].as_str().unwrap_or(&own);
            let service = format!("{namespace}/{}", backend["name"].as_str().unwrap_or_default());
            for host in list(&route["spec"]["hostnames"]).iter().filter_map(Value::as_str) {
                prefer(&mut services, service.clone(), host);
            }
        }
    }
    let mut found = BTreeMap::new();
    for endpoints in of("Endpoints") {
        let (namespace, service) = name(endpoints);
        let Some(site) = services.get(&format!("{namespace}/{service}")) else { continue };
        let addresses = list(&endpoints["subsets"]).into_iter().flat_map(|s| list(&s["addresses"]));
        for pod in addresses.filter(|a| a["targetRef"]["kind"] == "Pod") {
            let pod = pod["targetRef"]["name"].as_str().unwrap_or_default();
            prefer(&mut found, format!("{namespace}/{pod}"), site);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_the_sites_of_addresses_and_pods() {
        let records = json!([{"name": "www.a.example.", "values": ["52.1.1.1"]}, {"name": "a.example.", "values": ["52.1.1.1"]},
            {"name": "\\\\052.a.example.", "values": ["52.1.1.2"]}, {"name": "vpn.a.example.", "values": ["10.0.0.1"]},
            {"name": "lb.a.example.", "values": null}, {"name": "c.a.example.", "values": ["ec2-1.amazonaws.com."]}]);
        let found = names(serde_json::from_value::<Vec<Record>>(records).unwrap().into_iter());
        let expected = [("52.1.1.1", "a.example"), ("ec2-1.amazonaws.com", "c.a.example")];
        assert_eq!(found, expected.map(|(a, s)| (a.into(), s.into())).into());

        let named = |kind: &str, name: &str| json!({"kind": kind, "metadata": {"namespace": "shop", "name": name}});
        let with = |mut item: Value, key: &str, value: Value| {
            item[key] = value;
            item
        };
        let ends = |service: &str, pods: &[&str]| {
            let pods: Vec<_> = pods.iter().map(|p| json!({"targetRef": {"kind": "Pod", "name": p}})).collect();
            with(named("Endpoints", service), "subsets", json!([{ "addresses": pods }]))
        };
        let all = [
            with(
                named("Ingress", "i"),
                "spec",
                json!({"rules": [
                {"host": "shop.example.com", "http": {"paths": [{"backend": {"service": {"name": "web"}}}]}},
                {"host": "*.example.com", "http": {"paths": [{"backend": {"service": {"name": "any"}}}]}}, {"host": "x.example"}]}),
            ),
            with(
                named("HTTPRoute", "r"),
                "spec",
                json!({"hostnames": ["api.example.com"], "rules": [{"backendRefs": [{"name": "api"}]}]}),
            ),
            ends("web", &["web-1", "web-2"]),
            ends("api", &["api-1"]),
            ends("any", &["any-1"]),
        ];
        let expected =
            [("shop/web-1", "shop.example.com"), ("shop/web-2", "shop.example.com"), ("shop/api-1", "api.example.com")];
        assert_eq!(sites(&all), expected.map(|(p, s)| (p.into(), s.into())).into());
        assert!(sites(&[]).is_empty());
    }
}
