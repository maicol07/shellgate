//! The categories of the connections, as XPipe keeps them, and what Shellgate adds for the groups of EC2 instances.

use std::{collections::BTreeMap, path::Path};

use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, DEFAULT_CATEGORY, MAX_DEPTH, Named, now, rfc3339, sorted},
    edit::{self, EditError},
    store::Store,
    tree::Spot,
    vault::Vault,
};

/// "All connections", above every category of connections. A synchronized vault may not have it.
pub(crate) const ALL: &str = "bfb0b51a-e7a3-4ce4-8878-8d4cb5828d6c";

/// The file of a vault that XPipe does not know, and leaves as it is.
const GROUPS: &str = "shellgate/groups.json";

/// The default identity of the EC2 instances of each AWS profile. XPipe has one only for the categories.
pub(crate) fn groups(vault: &Path) -> BTreeMap<String, String> {
    let file = std::fs::read(vault.join(GROUPS)).ok();
    let groups: BTreeMap<String, Value> = file.and_then(|f| serde_json::from_slice(&f).ok()).unwrap_or_default();
    groups.into_iter().filter_map(|(id, group)| Some((id, group.get("identity")?.as_str()?.into()))).collect()
}

/// What the user can change in a category.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CategoryDraft {
    pub name: String,
    /// `None` for those directly in the vault.
    pub parent: Option<String>,
    /// See [`crate::vault::Category::default_identity`].
    pub identity: Option<String>,
}

/// A category and those above it, nearest first, or `None` if it is not for connections.
fn line<'a>(vault: &'a Vault, id: &str) -> Option<Vec<&'a str>> {
    let (mut id, _) = vault.categories.get_key_value(id)?;
    let mut out = vec![id.as_str()];
    while out.len() < MAX_DEPTH {
        let parent = vault.categories[id].parent.as_ref()?;
        if parent == ALL {
            return Some(out);
        }
        (id, _) = vault.categories.get_key_value(parent)?;
        out.push(id);
    }
    None
}

fn choices(vault: &Vault) -> Vec<Named> {
    let named = vault.categories.keys().filter_map(|id| {
        let names: Vec<&str> = line(vault, id)?.into_iter().rev().map(|c| vault.categories[c].name.as_str()).collect();
        Some(Named { id: id.clone(), name: names.join(" / ") })
    });
    sorted(named)
}

impl Catalog {
    /// The vault where a category can be changed. Those of the teams stay as they are.
    pub(crate) fn category_vault(&self, id: &str) -> Option<&Vault> {
        self.vaults().find(|v| v.writable && v.team.is_none() && line(v, id).is_some())
    }

    fn new_category_vault(&self, parent: Option<&str>) -> Option<&Vault> {
        match parent {
            Some(parent) => self.category_vault(parent),
            None => self.target(None).filter(|v| v.team.is_none()),
        }
    }

    /// Whether it is the one of every vault, which cannot be moved or deleted.
    pub fn is_default_category(id: &str) -> bool {
        id == DEFAULT_CATEGORY
    }

    /// The fields of a category that can be changed, if any.
    pub fn category_draft(&self, id: &str) -> Option<CategoryDraft> {
        let category = &self.category_vault(id)?.categories[id];
        Some(CategoryDraft {
            name: category.name.clone(),
            parent: category.parent.clone().filter(|p| p != ALL),
            identity: category.default_identity().map(Into::into),
        })
    }

    /// Where a category can go, or a new one in `parent`.
    pub fn parents_for(&self, id: Option<&str>, parent: Option<&str>) -> Vec<Named> {
        let vault = match id {
            Some(id) => self.category_vault(id),
            None => self.new_category_vault(parent),
        };
        let Some(vault) = vault else { return Vec::new() };
        let is_inside = |c: &Named| id.is_some_and(|id| line(vault, &c.id).is_some_and(|l| l.contains(&id)));
        choices(vault).into_iter().filter(|c| !is_inside(c)).collect()
    }

    /// The identities that can be the default of a category, or of a new one in `parent`.
    pub fn identities_for_category(&self, id: Option<&str>, parent: Option<&str>) -> Vec<Named> {
        let vault = match id {
            Some(id) => self.category_vault(id),
            None => self.new_category_vault(parent),
        };
        vault.map(|v| self.identities_within(v)).unwrap_or_default()
    }

    /// The vault that keeps the choices about an AWS profile, if they can be changed.
    fn group_vault(&self, profile: &str) -> Option<&Vault> {
        let is_profile = matches!(self.entry(profile).ok()?.store, Store::AwsProfile { .. });
        self.link_vault(profile).filter(|v| is_profile && v.writable && v.team.is_none())
    }

    /// The identities that can be the default of the instances of an AWS profile. None if it is not one.
    pub fn identities_for_group(&self, profile: &str) -> Vec<Named> {
        self.group_vault(profile).map(|v| self.identities_within(v)).unwrap_or_default()
    }

    /// The identity for the instances of an AWS profile that have none. It comes before the one of the category.
    pub fn group_identity(&self, profile: &str) -> Option<&str> {
        self.link_vault(profile)?.groups.get(profile).map(String::as_str)
    }

    pub fn set_group_identity(&self, profile: &str, identity: Option<&str>) -> Result<(), EditError> {
        let vault = self.group_vault(profile).ok_or(EditError::ReadOnly)?;
        edit::update_extra(&vault.dir, GROUPS, |groups| match identity {
            Some(identity) => drop(groups.insert(profile.into(), json!({ "identity": identity }))),
            None => drop(groups.remove(profile)),
        })
    }

    /// The categories for a connection, or for a new one without `id`. What is
    /// inside another system follows it, so it has none to choose.
    pub fn categories_for(&self, id: Option<&str>) -> Vec<Named> {
        if id.and_then(|id| self.entry(id).ok()).is_some_and(|e| !self.parents(e, false).is_empty()) {
            return Vec::new();
        }
        self.target(id).filter(|v| v.team.is_none()).map(choices).unwrap_or_default()
    }

    /// The categories that can be changed, each from the outermost down: some may have no connection.
    pub fn category_places(&self) -> Vec<Vec<Spot>> {
        let vaults = self.vaults().filter(|v| v.writable && v.team.is_none());
        let ids = vaults.flat_map(|v| v.categories.keys().filter(|id| line(v, id).is_some()));
        ids.map(|id| self.categories(id).into_iter().rev().collect()).collect()
    }

    /// Saves a category, or creates it when `id` is `None`. Returns its id.
    pub fn save_category(&self, id: Option<&str>, draft: &CategoryDraft) -> Result<String, EditError> {
        if !edit::is_line(&draft.name) {
            return Err(EditError::Invalid("name"));
        }
        let vault = match id {
            Some(id) => self.category_vault(id),
            None => self.new_category_vault(draft.parent.as_deref()),
        };
        let vault = vault.ok_or(EditError::ReadOnly)?;
        let above = match &draft.parent {
            Some(parent) => line(vault, parent).ok_or(EditError::ReadOnly)?,
            None => Vec::new(),
        };
        let parent = draft.parent.as_deref().unwrap_or(ALL);
        let fields = (draft.name.as_str(), parent, draft.identity.as_deref());
        let Some(id) = id else {
            let id = uuid::Uuid::new_v4().to_string();
            return edit::create_category(&vault.dir, &id, fields, &rfc3339(now())).map(|()| id);
        };
        if above.contains(&id) {
            return Err(EditError::InsideItself);
        }
        if Self::is_default_category(id) && self.category_draft(id).is_some_and(|old| old.parent != draft.parent) {
            return Err(EditError::DefaultCategory);
        }
        edit::update_category(&vault.dir, id, fields).map(|()| id.into())
    }

    /// Deletes a category. What is in it goes to the one above, or in the default
    /// one if there is none, as XPipe does.
    pub fn delete_category(&self, id: &str) -> Result<(), EditError> {
        if Self::is_default_category(id) {
            return Err(EditError::DefaultCategory);
        }
        let vault = self.category_vault(id).ok_or(EditError::ReadOnly)?;
        let parent = vault.categories[id].parent.as_deref().unwrap_or(ALL);
        let default = vault.categories.contains_key(DEFAULT_CATEGORY).then_some(DEFAULT_CATEGORY);
        edit::delete_category(&vault.dir, id, parent, if parent == ALL { default } else { Some(parent) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{crypto::tests::KEY_FILE, workspace::Source};

    fn load(dir: &Path) -> Catalog {
        let vault = Vault::load(&Source { dir: dir.into(), writable: true, own: true }).unwrap();
        Catalog::of(Default::default(), vec![vault])
    }

    fn read(dir: &Path, file: &str) -> Value {
        serde_json::from_slice(&std::fs::read(dir.join(file)).unwrap()).unwrap()
    }

    #[test]
    fn changes_the_categories() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let write = |path: &str, value: Value| {
            std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
            std::fs::write(dir.join(path), value.to_string()).unwrap();
        };
        std::fs::create_dir(dir.join(".git")).unwrap();
        std::fs::write(dir.join("vaultversion"), "25.4").unwrap();
        std::fs::write(dir.join("vaultkey"), KEY_FILE).unwrap();
        for (id, parent) in [(DEFAULT_CATEGORY, ALL), ("work", ALL), ("client", "work"), ("keys", "identities")] {
            write(&format!("categories/{id}/category.json"), json!({"name": id, "parentUuid": parent, "new": 1}));
        }
        let ssh = json!({"type": "ssh", "host": "h", "port": 22});
        let inside = json!({"type": "shellEnvironment", "host": "web", "shell": "bash"});
        for (id, category, store) in [("web", "client", &ssh), ("shell", "client", &inside), ("db", "work", &ssh)] {
            write(&format!("stores/{id}/entry.json"), json!({"name": id, "categoryUuid": category}));
            write(&format!("stores/{id}/store.json"), store.clone());
        }
        let category_of = |id: &str| read(dir, &format!("stores/{id}/entry.json"))["categoryUuid"].clone();
        let c = load(dir);
        assert!(c.category_draft("keys").is_none(), "the one of the identities");
        assert_eq!(c.parents_for(Some("work"), None).len(), 1, "neither itself nor what is in it");
        assert!(c.categories_for(Some("shell")).is_empty() && c.categories_for(Some("web")).len() == 3);

        let draft = |name: &str, parent: Option<&str>| CategoryDraft {
            name: name.into(),
            parent: parent.map(Into::into),
            identity: None,
        };
        assert!(matches!(c.save_category(Some("work"), &draft("x", Some("client"))), Err(EditError::InsideItself)));
        assert!(matches!(c.save_category(None, &draft(" ", None)), Err(EditError::Invalid(_))));
        assert!(matches!(c.save_category(None, &draft("x", Some("keys"))), Err(EditError::ReadOnly)));
        let moved = draft("Default", Some("work"));
        assert!(matches!(c.save_category(Some(DEFAULT_CATEGORY), &moved), Err(EditError::DefaultCategory)));
        assert!(matches!(c.delete_category(DEFAULT_CATEGORY), Err(EditError::DefaultCategory)));

        let made = c.save_category(None, &draft("Nuova", Some("client"))).unwrap();
        let png: crate::Png = std::sync::Arc::from({
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgba8(8, 8).write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        });
        c.set_icon(&made, Some(&png)).unwrap();
        assert_eq!(load(dir).other_icons(), [(made.clone(), png.clone())], "though made after the last loading");
        load(dir).set_icon(&made, None).unwrap();
        assert!(load(dir).other_icons().is_empty());

        // The default category is also in the vault of a team, which comes first here.
        let shared = tempfile::tempdir().unwrap();
        std::fs::create_dir(shared.path().join(".git")).unwrap();
        std::fs::write(shared.path().join("vaultversion"), "25.4").unwrap();
        std::fs::write(shared.path().join("vaultkey"), KEY_FILE).unwrap();
        for id in [DEFAULT_CATEGORY, "shared"] {
            let folder = shared.path().join("categories").join(id);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("category.json"), json!({"name": id, "parentUuid": ALL}).to_string()).unwrap();
        }
        let both = || {
            let vault = |dir: &Path| Vault::load(&Source { dir: dir.into(), writable: true, own: true }).unwrap();
            let team = crate::team::Team {
                id: uuid::Uuid::nil(),
                name: "T".into(),
                identities: Default::default(),
                references: Default::default(),
            };
            let team = Vault { team: Some(team), ..vault(shared.path()) };
            Catalog::of(Default::default(), vec![team, vault(dir)])
        };
        both().set_icon(DEFAULT_CATEGORY, Some(&png)).unwrap();
        assert!(both().icon(DEFAULT_CATEGORY).is_some() && load(dir).icon(DEFAULT_CATEGORY).is_some());
        assert!(matches!(both().set_icon("shared", Some(&png)), Err(EditError::ReadOnly)));
        assert!(!shared.path().join("shellgate").exists());
        both().set_icon(DEFAULT_CATEGORY, None).unwrap();
        c.save_category(Some("client"), &draft("ACME", Some("work"))).unwrap();
        let expected = json!({"name": "ACME", "parentUuid": "work", "new": 1});
        assert_eq!(read(dir, "categories/client/category.json"), expected);
        let with_identity = CategoryDraft { identity: Some("me".into()), ..draft("ACME", Some("work")) };
        c.save_category(Some("client"), &with_identity).unwrap();
        let expected =
            json!({"name": "ACME", "parentUuid": "work", "new": 1, "config": {"defaultIdentityStore": "me"}});
        assert_eq!(read(dir, "categories/client/category.json"), expected);
        assert_eq!(load(dir).category_draft("client"), Some(with_identity));
        let c = load(dir);
        let new = c.parents_for(None, None).into_iter().find(|n| n.name == "work / ACME / Nuova").unwrap().id;
        let file = read(dir, &format!("categories/{new}/category.json"));
        assert_eq!((&file["uuid"], &file["config"]["sync"]), (&json!(new), &json!(true)));
        assert!(c.category_places().iter().any(|p| p.last().is_some_and(|s| s.name == "Nuova")), "though empty");

        let mut web = c.draft("web").unwrap();
        web.category = "nowhere".into();
        assert!(matches!(c.save(Some("web"), &web), Err(EditError::ReadOnly)));
        web.category = new.clone();
        c.save(Some("web"), &web).unwrap();
        assert_eq!((category_of("web"), category_of("shell")), (json!(new), json!(new)), "with what is inside");

        load(dir).delete_category("client").unwrap();
        assert_eq!(read(dir, &format!("categories/{new}/category.json"))["parentUuid"], "work");
        load(dir).delete_category(&new).unwrap();
        assert_eq!(category_of("web"), "work");
        load(dir).delete_category("work").unwrap();
        assert_eq!((category_of("web"), category_of("db")), (json!(DEFAULT_CATEGORY), json!(DEFAULT_CATEGORY)));
        assert!(!dir.join("categories/work").exists());
    }
}
