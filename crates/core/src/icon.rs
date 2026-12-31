//! Icons of projects: found once on a site, then kept in the vault, so that other devices ask nobody.

use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};

use base64::{Engine, prelude::BASE64_STANDARD};
use image::{ImageFormat, ImageReader, Limits, imageops::FilterType};
use serde_json::{Value, json};
use url::Url;

use crate::{
    catalog::Catalog,
    edit::{self, EditError},
    process,
    repo::Repository,
    team::Team,
    vault::{Entry, Vault},
};

/// XPipe leaves this file as it is.
const ICONS: &str = "shellgate/icons.json";
/// Enough for the largest place that shows it, on a screen at 200%.
const SIDE: u32 = 64;
/// The largest icon that a vault may contain, and the largest image to download.
const KEPT: usize = 32 * 1024;
const LARGEST: u64 = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);

pub type Png = Arc<[u8]>;

#[derive(Debug, thiserror::Error)]
pub enum IconError {
    #[error("this is not the address of a site")]
    Address,
    #[error("no icon that can be shown was found there")]
    NotFound,
    #[error("the providers of logos only know the sites of the Internet")]
    NotPublic,
    #[error("the image is too large")]
    TooLarge,
    #[error("cannot read the image: {0}")]
    File(std::io::Error),
    #[error("no answer in time")]
    Timeout,
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Edit(#[from] EditError),
}

/// The icon of each connection. `None` hides the one of its project.
pub fn load(vault: &Path) -> BTreeMap<String, Option<Png>> {
    let file = std::fs::read(vault.join(ICONS)).ok();
    let icons: BTreeMap<String, Value> = file.and_then(|f| serde_json::from_slice(&f).ok()).unwrap_or_default();
    icons.into_iter().map(|(id, icon)| (id, icon["png"].as_str().and_then(kept))).collect()
}

/// Other people write in a vault: an icon must not be a trap for who decodes it.
fn kept(text: &str) -> Option<Png> {
    let bytes = BASE64_STANDARD.decode(text.get(..text.len()).filter(|t| t.len() <= KEPT * 4 / 3 + 4)?).ok()?;
    let size = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png).into_dimensions().ok()?;
    (size.0 <= SIDE && size.1 <= SIDE).then(|| bytes.into())
}

/// The icon of a site, such as `example.com` or `http://localhost:8080`.
pub fn site_icon(address: &str) -> Result<Png, IconError> {
    let (page, body) = get(&site(address)?)?;
    let mut found = links(&String::from_utf8_lossy(&body), &page);
    found.extend(page.join("/favicon.ico"));
    found.iter().find_map(|url| small(&get(url).ok()?.1)).ok_or(IconError::NotFound)
}

/// An image of this PC.
pub fn file_icon(file: &Path) -> Result<Png, IconError> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(file).map_err(IconError::File)?;
    file.take(LARGEST + 1).read_to_end(&mut bytes).map_err(IconError::File)?;
    if bytes.len() as u64 > LARGEST {
        return Err(IconError::TooLarge);
    }
    small(&bytes).ok_or(IconError::NotFound)
}

/// An image at a known address.
pub(crate) fn picture(address: &str) -> Result<Png, IconError> {
    small(&get(&site(address)?)?.1).ok_or(IconError::NotFound)
}

/// The picture of a project on GitLab, or of the owner on GitHub.
pub fn repository_icon(repository: &Repository) -> Result<Png, IconError> {
    let page = Url::parse(&repository.page()).map_err(|_| IconError::Address)?;
    let path = page.path().trim_matches('/');
    let picture = if page.host_str() == Some("github.com") {
        let owner = path.split('/').next().unwrap_or(path);
        page.join(&format!("/{owner}.png?size=128"))
    } else {
        let project = page.join(&format!("/api/v4/projects/{}", path.replace('/', "%2F")));
        let (_, answer) = get(&project.map_err(|_| IconError::Address)?)?;
        let answer: Value = serde_json::from_slice(&answer).map_err(|_| IconError::NotFound)?;
        let avatar = [&answer["avatar_url"], &answer["namespace"]["avatar_url"]].into_iter().find_map(Value::as_str);
        page.join(avatar.ok_or(IconError::NotFound)?)
    };
    small(&get(&picture.map_err(|_| IconError::Address)?)?.1).ok_or(IconError::NotFound)
}

pub(crate) fn site(address: &str) -> Result<Url, IconError> {
    let address = address.trim();
    let is_here = address.starts_with("localhost") || address.starts_with("127.");
    let full = match address.contains("://") {
        true => address.to_string(),
        false => format!("{}://{address}", if is_here { "http" } else { "https" }),
    };
    let url = Url::parse(&full).map_err(|_| IconError::Address)?;
    let is_plain = url.username().is_empty() && url.password().is_none() && url.host().is_some();
    if matches!(url.scheme(), "http" | "https") && is_plain { Ok(url) } else { Err(IconError::Address) }
}

/// What an address contains, and where it was in the end. Windows and macOS come with `curl`.
fn get(url: &Url) -> Result<(Url, Vec<u8>), IconError> {
    let system = std::env::var_os("SystemRoot").map_or_else(PathBuf::new, |r| Path::new(&r).join("System32"));
    let curl = if cfg!(windows) { system.join("curl.exe") } else { "/usr/bin/curl".into() };
    let mut command = Command::new(curl);
    // `--disable` must be the first: it ignores the settings of the user, which may contain passwords.
    command.args(["--disable", "--silent", "--show-error", "--fail", "--location", "--globoff", "--compressed"]);
    command.args(["--proto", "=http,https", "--proto-redir", "=http,https", "--max-redirs", "5", "--max-time", "15"]);
    command.args([
        "--max-filesize",
        &LARGEST.to_string(),
        "--write-out",
        "%{stderr}%{url_effective}",
        "--url",
        url.as_str(),
    ]);
    let output = process::run(&mut command, TIMEOUT).map_err(|e| IconError::Failed(e.to_string()))?;
    let (error, reached) = output.stderr.trim().rsplit_once('\n').unwrap_or(("", output.stderr.trim()));
    match output.status {
        None => Err(IconError::Timeout),
        Some(status) if status.success() => Ok((Url::parse(reached).map_err(|_| IconError::Address)?, output.stdout)),
        Some(_) => Err(IconError::Failed(error.trim().trim_start_matches("curl: ").into())),
    }
}

/// The icons that a page declares, the largest first.
// ponytail: looks only at the text of each `<link>`, a real parser if some site needs it.
fn links(html: &str, page: &Url) -> Vec<Url> {
    let lower = html.to_ascii_lowercase();
    let mut found: Vec<(u32, Url)> = lower
        .match_indices("<link")
        .filter_map(|(start, _)| {
            let tag = &html[start..start + lower[start..].find('>')?];
            let rel = attribute(tag, "rel")?.to_ascii_lowercase();
            let is_touch = rel.contains("apple-touch-icon");
            if !is_touch && !rel.split_whitespace().any(|r| r == "icon") {
                return None;
            }
            let url = page.join(&attribute(tag, "href")?.replace("&amp;", "&")).ok()?;
            let sizes = attribute(tag, "sizes").unwrap_or_default().to_ascii_lowercase();
            let size = match sizes.split('x').next().and_then(|s| s.trim().parse().ok()) {
                Some(size) => size,
                None if is_touch => 180,
                None if url.path().ends_with(".svg") => SIDE,
                None => 32,
            };
            matches!(url.scheme(), "http" | "https").then_some((size, url))
        })
        .collect();
    found.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
    // A page could declare thousands.
    found.into_iter().take(6).map(|(_, url)| url).collect()
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let start = lower.match_indices(name).find_map(|(i, _)| {
        let is_whole = lower[..i].ends_with(|c: char| c.is_ascii_whitespace() || c == '"' || c == '\'');
        let rest = lower[i + name.len()..].trim_start();
        (is_whole && rest.starts_with('=')).then(|| lower.len() - rest.len() + 1)
    })?;
    let value = tag[start..].trim_start();
    match value.chars().next()? {
        quote @ ('"' | '\'') => value[1..].split(quote).next(),
        _ => value.split_whitespace().next(),
    }
}

/// Any image, as a small PNG.
fn small(bytes: &[u8]) -> Option<Png> {
    let image = vector(bytes).or_else(|| {
        let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        reader.decode().ok()
    })?;
    let is_large = image.width() > SIDE || image.height() > SIDE;
    let image = if is_large { image.resize(SIDE, SIDE, FilterType::Lanczos3) } else { image };
    let mut out = Cursor::new(Vec::new());
    image.into_rgba8().write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner().into()).filter(|png: &Png| png.len() <= KEPT)
}

fn vector(bytes: &[u8]) -> Option<image::DynamicImage> {
    let mut options = resvg::usvg::Options::default();
    // By default an SVG can include files of this PC.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = resvg::usvg::Tree::from_data(bytes, &options).ok()?;
    let scale = SIDE as f32 / tree.size().width().max(tree.size().height());
    let mut pixels = resvg::tiny_skia::Pixmap::new(SIDE, SIDE)?;
    let center = |side: f32| (SIDE as f32 - side * scale) / 2.0;
    let place = resvg::tiny_skia::Transform::from_scale(scale, scale)
        .post_translate(center(tree.size().width()), center(tree.size().height()));
    resvg::render(&tree, place, &mut pixels.as_mut());
    image::load_from_memory(&pixels.encode_png().ok()?).ok()
}

impl Catalog {
    /// The icon chosen for a connection, or else for the project that has its repository.
    pub fn icon(&self, id: &str) -> Option<Png> {
        let chosen = |id: &str| self.icon_vault(id)?.icons.get(id).cloned();
        chosen(id).or_else(|| chosen(&self.owner(id)?.id())).flatten()
    }

    /// The icons chosen for the categories, the services and the identities, by id.
    pub fn other_icons(&self) -> Vec<(String, Png)> {
        let is_other = |e: &Entry| e.type_name.ends_with("Service") || e.type_name.ends_with("Identity");
        let entries = self.entries().filter(|(_, e)| is_other(e)).map(|(id, _)| id);
        let shared = self.vaults().filter_map(|v| v.team.as_ref()).flat_map(|t| t.identities.keys());
        let ids = self.vaults().flat_map(|v| v.categories.keys()).chain(entries).chain(shared);
        ids.filter_map(|id| Some((id.clone(), self.icon(id)?))).collect()
    }

    /// The vault with the icon of a connection, a service, a category or an identity,
    /// even if it was made after the last loading.
    ///
    /// The default category has the same id in every vault: the one that can be changed comes first.
    fn icon_vault(&self, id: &str) -> Option<&Vault> {
        let is_new = |v: &&Vault| {
            let has = |folder: &str| v.dir.join(folder).join(id).is_dir();
            let asks = || Team::of(&v.dir).ok().flatten().is_some_and(|t| t.identities.contains_key(id));
            let is_there = has("stores") || if v.team.is_none() { has("categories") } else { asks() };
            v.writable && !id.contains('/') && is_there
        };
        let has_category = |v: &&Vault| v.categories.contains_key(id);
        let category = || self.category_vault(id).or_else(|| self.vaults().find(has_category));
        let asks = |v: &&Vault| v.team.as_ref().is_some_and(|t| t.identities.contains_key(id));
        let known = || category().or_else(|| self.vaults().find(asks)).or_else(|| self.vaults().find(is_new));
        if self.vault_of(id).is_some() { self.link_vault(id) } else { known().or_else(|| self.link_vault(id)) }
    }

    /// The connection, or the project that has its repository: the picture of a repository is for all its containers.
    pub fn repository_owner(&self, id: &str) -> String {
        let owner = self.repository(id).and_then(|(_, owner)| owner).and_then(|_| self.owner(id));
        owner.map_or_else(|| id.into(), |o| o.id())
    }

    /// Shows an icon on every device, or the usual one of its kind.
    pub fn set_icon(&self, id: &str, icon: Option<&Png>) -> Result<(), EditError> {
        // The categories of a team are not changed.
        let can_change = |v: &&Vault| v.writable && (v.team.is_none() || !v.categories.contains_key(id));
        let vault = self.icon_vault(id).filter(can_change).ok_or(EditError::ReadOnly)?;
        let has_project_icon = self.owner(id).is_some_and(|o| self.icon(&o.id()).is_some());
        edit::update_extra(&vault.dir, ICONS, |icons| match icon {
            Some(png) => drop(icons.insert(id.into(), json!({ "png": BASE64_STANDARD.encode(png) }))),
            None if has_project_icon => drop(icons.insert(id.into(), json!({}))),
            None => drop(icons.remove(id)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_icons_of_a_page() {
        let page = Url::parse("https://a.example/x/").unwrap();
        let html = r#"<LINK rel="shortcut icon" href='/f.ico'><link href=t.png rel=apple-touch-icon>
            <link rel="mask-icon" href="/no.svg"><link rel="icon" sizes="512x512" href="//cdn.example/b.png?a=1&amp;b=2">
            <link rel=icon href="data:image/png;base64,AA"><link rel="icon" href="file:///c:/x"><link rel="icon"#;
        let found: Vec<String> = links(html, &page).iter().map(Url::to_string).collect();
        assert_eq!(
            found,
            ["https://cdn.example/b.png?a=1&b=2", "https://a.example/x/t.png", "https://a.example/f.ico"]
        );
    }

    #[test]
    fn accepts_only_addresses_of_sites() {
        assert_eq!(site(" example.com ").unwrap().as_str(), "https://example.com/");
        assert_eq!(site("localhost:8080").unwrap().as_str(), "http://localhost:8080/");
        for bad in ["", "file:///c:/x", "ftp://a", "https://u:p@a", "-o x"] {
            assert!(site(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn keeps_only_small_images() {
        let svg =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 20"><rect width="10" height="20"/></svg>"#;
        let png = small(svg).unwrap();
        assert_eq!(kept(&BASE64_STANDARD.encode(&png)), Some(png));
        let mut large = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(500, 100).write_to(&mut large, ImageFormat::Png).unwrap();
        assert_eq!(kept(&BASE64_STANDARD.encode(large.get_ref())), None);
        let png = small(large.get_ref()).unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().width(), SIDE);
        assert_eq!((small(b"<html>"), kept("x")), (None, None));

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("icon");
        std::fs::write(&file, svg).unwrap();
        assert_eq!(file_icon(&file).unwrap(), small(svg).unwrap());
        std::fs::write(&file, vec![b' '; LARGEST as usize + 1]).unwrap();
        assert!(matches!(file_icon(&file), Err(IconError::TooLarge)));
        assert!(matches!(file_icon(&dir.path().join("none")), Err(IconError::File(_))));
    }
}
