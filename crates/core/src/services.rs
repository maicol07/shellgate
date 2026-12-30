//! The services of XPipe: a port of a system, with a name and how to open it.

use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, now, rfc3339},
    edit::{self, EditError},
    store::Store,
    tunnel,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// Not said.
    None,
    Http,
    Https,
    /// XPipe opens it with a command of the vault, which Shellgate never runs.
    Custom,
}

/// What the user can change in a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceDraft {
    pub name: String,
    pub port: u16,
    pub protocol: Protocol,
    /// Only for the sites.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortService {
    pub id: String,
    pub draft: ServiceDraft,
    /// XPipe makes the others by itself.
    pub editable: bool,
}

fn is_path(path: &str) -> bool {
    path.chars().all(|c| c.is_ascii_graphic() && !"\"<>\\^`{|}".contains(c))
}

impl ServiceDraft {
    fn read(name: &str, raw: &Value) -> Option<Self> {
        let protocol = &raw["serviceProtocolType"];
        Some(Self {
            name: name.into(),
            port: raw["remotePort"].as_u64()?.try_into().ok().filter(|p| *p != 0)?,
            protocol: match protocol["type"].as_str() {
                None | Some("none") => Protocol::None,
                Some("http") => Protocol::Http,
                Some("https") => Protocol::Https,
                Some(_) => Protocol::Custom,
            },
            path: protocol["path"].as_str().unwrap_or_default().into(),
        })
    }

    fn check(&self) -> Result<(), EditError> {
        match self {
            _ if !edit::is_line(&self.name) => Err(EditError::Invalid("name")),
            _ if self.port == 0 => Err(EditError::Invalid("port")),
            _ if !is_path(&self.path) => Err(EditError::Invalid("path")),
            _ => Ok(()),
        }
    }

    fn protocol(&self) -> Value {
        let path = Some(&self.path).filter(|p| !p.is_empty());
        match self.protocol {
            Protocol::Http => json!({"type": "http", "path": path}),
            Protocol::Https => json!({"type": "https", "path": path}),
            Protocol::None | Protocol::Custom => json!({"type": "none"}),
        }
    }

    /// The address to open in a browser, when the port `local` of this PC leads to the service.
    pub fn page(&self, local: u16) -> Option<String> {
        let scheme = match self.protocol {
            Protocol::None => return Some(tunnel::page(self.port, local)),
            Protocol::Http => "http",
            Protocol::Https => "https",
            Protocol::Custom => return None,
        };
        let path = self.path.trim_start_matches('/');
        is_path(path).then(|| format!("{scheme}://localhost:{local}/{path}"))
    }
}

impl Catalog {
    /// The services of a connection, by port.
    pub fn services(&self, host: &str) -> Vec<PortService> {
        let services = self.entries().filter(|(id, e)| {
            e.type_name.ends_with("Service") && e.raw["host"].as_str() == Some(host) && self.refer(id, host).is_ok()
        });
        let mut out: Vec<PortService> = services
            .filter_map(|(id, entry)| {
                let draft = ServiceDraft::read(&entry.name, &entry.raw)?;
                let editable = entry.type_name == "customService" && self.vault_of(id).is_some_and(|v| v.writable);
                Some(PortService { id: id.clone(), draft, editable })
            })
            .collect();
        out.sort_by(|a, b| (a.draft.port, &a.draft.name, &a.id).cmp(&(b.draft.port, &b.draft.name, &b.id)));
        out
    }

    /// The service that says how to open a port, if there is one.
    pub fn service_on(&self, host: &str, port: u16) -> Option<ServiceDraft> {
        let mut services = self.services(host).into_iter().map(|s| s.draft);
        services.find(|s| s.port == port && s.protocol != Protocol::None)
    }

    /// Whether a service can be added to a connection. Not in the vault of a
    /// team, which has only what [`Catalog::publication`] allows.
    pub fn takes_services(&self, host: &str) -> bool {
        self.vault_of(host).is_some_and(|v| {
            v.writable && v.team.is_none() && matches!(v.entries[host].store, Store::Ssh { .. } | Store::Docker { .. })
        })
    }

    /// Saves a service, or adds it to `host` when `id` is `None`. Returns its id.
    pub fn save_service(&self, host: &str, id: Option<&str>, draft: &ServiceDraft) -> Result<String, EditError> {
        draft.check()?;
        let old = match id {
            Some(id) => {
                let old = self.services(host).into_iter().find(|s| s.id == id && s.editable);
                Some(old.ok_or(EditError::ReadOnly)?)
            }
            None => None,
        };
        if draft.protocol == Protocol::Custom && old.as_ref().is_none_or(|o| o.draft.protocol != Protocol::Custom) {
            return Err(EditError::Invalid("protocol"));
        }
        if let Some(PortService { id, draft: old, .. }) = old {
            let vault = self.vault_of(&id).ok_or(EditError::ReadOnly)?;
            return edit::update_store(&vault.dir, &id, &draft.name, |store| {
                if old.port != draft.port {
                    store["remotePort"] = json!(draft.port);
                }
                if old.protocol != draft.protocol {
                    store["serviceProtocolType"] = draft.protocol();
                } else if old.path != draft.path {
                    store["serviceProtocolType"]["path"] = draft.protocol()["path"].take();
                }
            })
            .map(|()| id);
        }
        let vault = self.vault_of(host).filter(|_| self.takes_services(host)).ok_or(EditError::ReadOnly)?;
        let store = json!({
            "type": "customService", "remotePort": draft.port, "localPort": null, "serviceProtocolType": draft.protocol(),
            "host": host, "address": null, "gateway": null, "tunnelToLocalhost": true,
        });
        let id = uuid::Uuid::new_v4().to_string();
        edit::put(&vault.dir, &id, &draft.name, &vault.entries[host].category, &store, &rfc3339(now())).map(|()| id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{crypto::tests::KEY_FILE, vault::Vault, workspace::Source};

    #[test]
    fn changes_the_services() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let write = |id: &str, store: Value| {
            std::fs::create_dir_all(dir.join("stores").join(id)).unwrap();
            let entry = json!({"name": id, "categoryUuid": "c"}).to_string();
            std::fs::write(dir.join(format!("stores/{id}/entry.json")), entry).unwrap();
            std::fs::write(dir.join(format!("stores/{id}/store.json")), store.to_string()).unwrap();
        };
        std::fs::create_dir(dir.join(".git")).unwrap();
        std::fs::write(dir.join("vaultversion"), "25.4").unwrap();
        std::fs::write(dir.join("vaultkey"), KEY_FILE).unwrap();
        let command = json!({"type": "custom", "commandTemplate": "calc"});
        write("web", json!({"type": "ssh", "host": "h", "port": 22}));
        write("run", json!({"type": "customService", "host": "web", "remotePort": 9, "serviceProtocolType": command}));
        write("auto", json!({"type": "fixedService", "host": "web", "remotePort": 10, "serviceProtocolType": null}));
        let load = || {
            let vault = Vault::load(&Source { dir: dir.into(), writable: true, own: true }).unwrap();
            Catalog::of(Default::default(), vec![vault])
        };
        let mut draft =
            ServiceDraft { name: "Grafana".into(), port: 3000, protocol: Protocol::Https, path: "d/1?a=b".into() };
        load().save_service("web", None, &draft).unwrap();
        let services = load().services("web");
        let shown: Vec<_> = services.iter().map(|s| (s.draft.port, s.editable, s.draft.page(80))).collect();
        let site = |s: &str| Some(s.to_string());
        let expected = [
            (9, true, None),
            (10, false, site("http://localhost:80")),
            (3000, true, site("https://localhost:80/d/1?a=b")),
        ];
        assert_eq!(shown, expected);
        let said = |port| load().service_on("web", port).map(|s| s.name);
        assert_eq!((said(9), said(10), said(3000)), (Some("run".into()), None, Some("Grafana".into())));
        assert_eq!(services[2].draft, draft);
        assert_eq!(load().ports("web").len(), 3);

        draft.path = "\u{202e}x y".into();
        assert!(draft.page(80).is_none());
        assert!(matches!(load().save_service("web", None, &draft), Err(EditError::Invalid("path"))));
        draft.path.clear();
        let custom = ServiceDraft { protocol: Protocol::Custom, ..draft.clone() };
        assert!(matches!(load().save_service("web", None, &custom), Err(EditError::Invalid("protocol"))));
        assert!(matches!(load().save_service("web", Some("auto"), &draft), Err(EditError::ReadOnly)));

        // The command stays as it is until the user chooses something else.
        load().save_service("web", Some("run"), &custom).unwrap();
        let raw = || load().entry("run").unwrap().raw.clone();
        assert_eq!((&raw()["serviceProtocolType"], &raw()["remotePort"]), (&command, &json!(3000)));
        load().save_service("web", Some("run"), &draft).unwrap();
        assert_eq!(raw()["serviceProtocolType"], json!({"type": "https", "path": null}));
        load().delete("run").unwrap();
        assert_eq!(load().services("web").len(), 2);
    }
}
