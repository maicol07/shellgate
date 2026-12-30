//! Logos of the sites that the systems serve, only for who turned them on. They stay on this PC, not in the vault.

use std::{
    collections::BTreeSet,
    net::IpAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{
    catalog::{Catalog, Place},
    domains,
    icon::{self, IconError, Png},
    paths::{self, PathsError},
    store::Store,
};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// What the cache has for a site without a logo, and for one that did not answer.
const NOTHING: &[u8] = b"";
const NO_ANSWER: &[u8] = b"?";
const AT_ONCE: usize = 8;

/// Who gives the logos of the sites.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Logos {
    #[default]
    Off,
    Site,
    /// It learns the names of the systems, as the ones below.
    Google,
    DuckDuckGo,
}

impl Logos {
    fn find(self, domain: &str) -> Result<Png, IconError> {
        match self {
            Self::Off => Err(IconError::NotFound),
            Self::Site => icon::site_icon(domain),
            Self::Google => icon::picture(&format!("https://www.google.com/s2/favicons?sz=64&domain={domain}")),
            Self::DuckDuckGo => icon::picture(&format!("https://icons.duckduckgo.com/ip3/{domain}.ico")),
        }
    }

    /// The logo of a site that the user writes. Only the site itself may be of a private network.
    pub fn icon(self, address: &str) -> Result<Png, IconError> {
        if matches!(self, Self::Off | Self::Site) {
            return icon::site_icon(address);
        }
        let url = icon::site(address)?;
        let domain = url.host_str().filter(|h| is_public_name(h)).ok_or(IconError::NotPublic)?;
        self.find(domain)
    }

    fn file(self, domain: &str) -> Result<PathBuf, PathsError> {
        // The prefix avoids the names that Windows reserves, such as `con`.
        Ok(paths::cache_dir()?.join("logos").join(format!("{self:?}").to_lowercase()).join(format!("site-{domain}")))
    }
}

/// A name that a site of the Internet can have. Those of a private network must not reach a provider.
pub(crate) fn is_public_name(name: &str) -> bool {
    let is_label = |l: &str| {
        !l.is_empty() && !l.starts_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    let private = ["local", "internal", "lan", "home", "corp", "intranet", "localhost", "localdomain", "arpa"];
    let last = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    name.len() <= 200
        && name.contains('.')
        && name.split('.').all(is_label)
        && name.parse::<IpAddr>().is_err()
        && !last.bytes().all(|b| b.is_ascii_digit())
        && !private.contains(&last.as_str())
        && !name.to_ascii_lowercase().ends_with(".amazonaws.com")
}

/// Whether what the cache has must be asked again.
fn is_old(file: &Path) -> bool {
    let age = std::fs::metadata(file).and_then(|m| m.modified()).ok().map(|t| t.elapsed().unwrap_or_default());
    let Some(age) = age else { return true };
    let keep = match std::fs::read(file).as_deref() {
        Ok(NOTHING) => 7,
        Ok(NO_ANSWER) => 1,
        _ => 30,
    };
    age > DAY * keep
}

impl Catalog {
    /// The site of a system: its own name, or one that leads to it. See [`crate::domains`].
    pub(crate) fn site(&self, id: &str) -> Option<String> {
        let place = self.place(id);
        if let Some(Place::Pod { source, namespace, name }) = &place {
            return self.snapshot(source)?.domains.get(&format!("{}/{name}", namespace.as_deref()?)).cloned();
        }
        let instance = place.as_ref().and_then(|p| self.instance(p));
        let entry = self.entry(id).ok();
        let host = entry.and_then(|e| match &e.store {
            Store::Ssh { host, .. } => Some(host.as_str()),
            Store::AwsEc2Instance { .. } => e.address.as_deref(),
            _ => None,
        });
        let known = |address: &str| self.snapshots().find_map(|s| s.domains.get(address)).cloned();
        let mut addresses =
            instance.into_iter().flat_map(|i| [&i.public_ip, &i.public_name]).flatten().map(String::as_str).chain(host);
        let site = addresses.find_map(|a| if is_public_name(a) { Some(a.into()) } else { known(a) });
        site.filter(|s| is_public_name(s)).map(|s| s.to_ascii_lowercase())
    }

    /// The logo of a system, if it was already found.
    pub fn logo(&self, id: &str) -> Option<Png> {
        let logos = self.workspace().logos;
        if logos == Logos::Off {
            return None;
        }
        let bytes = std::fs::read(logos.file(&self.site(id)?).ok()?).ok()?;
        (bytes.len() > NO_ANSWER.len()).then(|| bytes.into())
    }

    /// Looks for the logos that are missing or old. Says whether there is something new to show.
    pub fn fetch_logos(&self) -> Result<bool, PathsError> {
        let logos = self.workspace().logos;
        if logos == Logos::Off {
            return Ok(false);
        }
        let has_changed = domains::refresh(self)?;
        // The names just read are for a new catalog.
        let updated = has_changed.then(|| Self::load(self.workspace()).ok()).flatten();
        let items = updated.as_ref().unwrap_or(self).items();
        let sites: BTreeSet<String> = items.into_iter().filter_map(|i| i.site).collect();
        let mut wanted = Vec::new();
        for site in sites {
            let file = logos.file(&site)?;
            if is_old(&file) {
                wanted.push((site, file));
            }
        }
        for sites in wanted.chunks(AT_ONCE) {
            std::thread::scope(|scope| {
                for (site, file) in sites {
                    scope.spawn(move || keep(file, logos.find(site)));
                }
            });
        }
        Ok(has_changed || !wanted.is_empty())
    }
}

/// The cache is only a help: what cannot be written is asked again.
fn keep(file: &Path, found: Result<Png, IconError>) {
    let bytes = match &found {
        Ok(png) => png,
        // The exit code of `curl` for an answer such as 404.
        Err(IconError::Failed(reason)) if !reason.starts_with("(22)") => NO_ANSWER,
        Err(IconError::Timeout) => NO_ANSWER,
        Err(_) => NOTHING,
    };
    // An old logo is better than none.
    let has_logo = std::fs::metadata(file).is_ok_and(|m| m.len() > 1);
    if found.is_err() && has_logo {
        let old = std::fs::read(file).unwrap_or_default();
        let _ = std::fs::write(file, old);
        return;
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, bytes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_only_for_public_names() {
        for good in ["example.com", "a-b.example.co.uk", "xn--caff-8oa.it"] {
            assert!(is_public_name(good), "{good}");
        }
        let bad = [
            "",
            "nas",
            "10.0.0.1",
            "::1",
            "nas.local",
            "db.INTERNAL",
            "a..b",
            "-o.com",
            "a/../b.com",
            "a.com?x",
            "ec2-1-2-3-4.eu-west-1.compute.amazonaws.com",
            "1.2.3",
        ];
        for bad in bad {
            assert!(!is_public_name(bad), "{bad}");
        }
        for private in ["https://nas.local/x", "10.0.0.1:8080", "localhost"] {
            assert!(matches!(Logos::Google.icon(private), Err(IconError::NotPublic)), "{private}");
        }
    }

    #[test]
    fn remembers_what_a_site_answered() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("site-a.example");
        assert!(is_old(&file));
        keep(&file, Err(IconError::Failed("(6) Could not resolve host".into())));
        assert_eq!((std::fs::read(&file).unwrap().as_slice(), is_old(&file)), (NO_ANSWER, false));
        keep(&file, Err(IconError::Failed("(22) 404".into())));
        assert_eq!(std::fs::read(&file).unwrap(), NOTHING);
        keep(&file, Ok(b"png"[..].into()));
        keep(&file, Err(IconError::Timeout));
        assert_eq!(std::fs::read(&file).unwrap(), b"png", "an old logo is better than none");
    }
}
