//! The commands that change the identities, the categories and the services of the vault.

use std::error::Error;

use clap::{Args, Subcommand, ValueEnum};
use shellgate_core::{
    Catalog, CategoryDraft, IdentityDraft, KeyDraft, Named, PasswordDraft, Protocol, ServiceDraft, visible,
};

use crate::pick;

type Done = Result<(), Box<dyn Error>>;

#[derive(Subcommand)]
pub enum IdentityAction {
    /// Add an identity to the vault
    Add {
        name: String,
        #[command(flatten)]
        fields: IdentityFields,
    },
    /// Change an identity. What is not given stays as it is
    Edit {
        /// Name or id
        identity: String,
        /// New name
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        fields: IdentityFields,
    },
    /// Delete an identity that nothing uses
    Delete {
        /// Name or id
        identity: String,
    },
    /// Choose the identity of the EC2 instances of an AWS profile that have none. Without one, show it
    Default {
        /// Name, part of the name, or id
        profile: String,
        /// Name or id
        identity: Option<String>,
        /// Go back to that of the category
        #[arg(long, conflicts_with = "identity")]
        clear: bool,
    },
}

#[derive(Args)]
pub struct IdentityFields {
    /// User name. Empty for none
    #[arg(long)]
    user: Option<String>,
    /// Where its password comes from. `vault` asks for it here, and keeps it encrypted
    #[arg(long, value_enum)]
    password: Option<PasswordKind>,
    /// Entry of the password manager of XPipe. Only XPipe uses it
    #[arg(long, conflicts_with = "password")]
    password_entry: Option<String>,
    /// Which SSH key it uses
    #[arg(long, value_enum, group = "ssh_key")]
    key: Option<KeyKind>,
    /// Use only this key of the SSH agent, by its public half
    #[arg(long, group = "ssh_key")]
    public_key: Option<String>,
    /// Name of a key in the agent of the password manager
    #[arg(long, group = "ssh_key")]
    key_name: Option<String>,
    /// Name of a key file that XPipe has put in the vault
    #[arg(long, group = "ssh_key")]
    key_file: Option<String>,
    /// Ask here for the passphrase of the key file
    #[arg(long, requires = "key_file")]
    passphrase: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum PasswordKind {
    None,
    /// Asked at every connection
    Ask,
    Vault,
}

#[derive(Clone, Copy, ValueEnum)]
enum KeyKind {
    None,
    /// Any key of the SSH agent
    Agent,
    /// What SSH finds by itself
    External,
}

#[derive(Subcommand)]
pub enum CategoryAction {
    /// Create a category
    Add {
        name: String,
        /// The category to put it in. Without one, it is at the top
        #[arg(long = "in", value_name = "CATEGORY")]
        parent: Option<String>,
        /// Identity of its EC2 instances that have none
        #[arg(long)]
        identity: Option<String>,
    },
    /// Change a category. What is not given stays as it is
    Edit {
        /// Name, names from the top separated by " / ", or id
        category: String,
        /// New name
        #[arg(long)]
        name: Option<String>,
        /// Move it into this category
        #[arg(long = "in", value_name = "CATEGORY")]
        parent: Option<String>,
        /// Move it to the top
        #[arg(long, conflicts_with = "parent")]
        top: bool,
        /// Identity of its EC2 instances that have none
        #[arg(long)]
        identity: Option<String>,
        /// Use the identity of the category above
        #[arg(long, conflicts_with = "identity")]
        no_identity: bool,
    },
    /// Delete a category. What is in it moves to the one above
    Delete {
        /// Name, names from the top separated by " / ", or id
        category: String,
    },
    /// Move a connection to a category
    Move {
        /// Name, part of the name, or id
        connection: String,
        /// Name, names from the top separated by " / ", or id
        category: String,
    },
}

#[derive(Subcommand)]
pub enum ServiceAction {
    /// List the services of a connection
    List {
        /// Name, part of the name, or id
        connection: String,
    },
    /// Add a service to a connection
    Add {
        /// Name, part of the name, or id
        connection: String,
        name: String,
        #[arg(value_parser = clap::value_parser!(u16).range(1..))]
        port: u16,
        #[arg(long, value_enum)]
        protocol: Option<Web>,
        /// The page to open, such as /login
        #[arg(long, requires = "protocol")]
        path: Option<String>,
    },
    /// Change a service. What is not given stays as it is
    Edit {
        /// Name, part of the name, or id
        connection: String,
        /// Name or id
        service: String,
        /// New name
        #[arg(long)]
        name: Option<String>,
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
        port: Option<u16>,
        #[arg(long, value_enum)]
        protocol: Option<Web>,
        /// The page to open, such as /login
        #[arg(long)]
        path: Option<String>,
    },
    /// Delete a service
    Delete {
        /// Name, part of the name, or id
        connection: String,
        /// Name or id
        service: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Web {
    None,
    Http,
    Https,
}

impl From<Web> for Protocol {
    fn from(web: Web) -> Self {
        match web {
            Web::None => Self::None,
            Web::Http => Self::Http,
            Web::Https => Self::Https,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum IconOf {
    Connection,
    Category,
    Service,
    Identity,
}

impl IconOf {
    pub fn find(self, catalog: &Catalog, name: &str) -> Result<String, Box<dyn Error>> {
        Ok(match self {
            Self::Connection => catalog.find(name)?.id,
            Self::Category => find_category(catalog, name)?,
            Self::Identity => pick(&catalog.identities(), name)?.id.clone(),
            Self::Service => {
                let services = catalog.items().into_iter().flat_map(|i| catalog.services(&i.id));
                let named: Vec<Named> = services.map(|s| Named { id: s.id, name: s.draft.name }).collect();
                pick(&named, name)?.id.clone()
            }
        })
    }
}

fn ask_secret(what: &str) -> Result<String, Box<dyn Error>> {
    let secret = rpassword::prompt_password(format!("{what}: "))?;
    if secret.is_empty() { Err(format!("the {} is empty", what.to_lowercase()).into()) } else { Ok(secret) }
}

impl IdentityFields {
    fn apply(self, draft: &mut IdentityDraft, files: &[String]) -> Done {
        if let Some(user) = self.user {
            draft.user = user;
        }
        match (self.password, self.password_entry) {
            (_, Some(entry)) => draft.password = PasswordDraft::Manager(entry),
            (Some(PasswordKind::None), _) => draft.password = PasswordDraft::None,
            (Some(PasswordKind::Ask), _) => draft.password = PasswordDraft::Prompt,
            (Some(PasswordKind::Vault), _) => draft.password = PasswordDraft::Vault(ask_secret("Password")?),
            (None, None) => {}
        }
        match self.key {
            Some(KeyKind::None) => draft.key = KeyDraft::None,
            Some(KeyKind::Agent) => draft.key = KeyDraft::Agent(String::new()),
            Some(KeyKind::External) => draft.key = KeyDraft::External,
            None => {}
        }
        if let Some(key) = self.public_key {
            draft.key = KeyDraft::Agent(key);
        }
        if let Some(name) = self.key_name {
            draft.key = KeyDraft::Manager(name);
        }
        if let Some(name) = self.key_file {
            let is_it = |f: &&String| **f == name || f.rsplit('/').next() == Some(&name);
            let file = files.iter().find(is_it).cloned().ok_or_else(|| match files {
                [] => "XPipe has put no key in the vault".to_string(),
                _ => format!("no such key in the vault. There are: {}", visible(&files.join(", "))),
            })?;
            let passphrase = if self.passphrase { ask_secret("Passphrase")? } else { String::new() };
            draft.key = KeyDraft::File { file, passphrase };
        }
        Ok(())
    }
}

pub fn identity(catalog: &Catalog, action: Option<IdentityAction>) -> Done {
    let find = |name: &str| -> Result<String, String> {
        let named = catalog.identity_list().into_iter().map(|i| Named { id: i.id, name: i.name });
        Ok(pick(&named.collect::<Vec<_>>(), name)?.id.clone())
    };
    match action {
        None => {
            for identity in catalog.identity_list() {
                let mut details = vec![identity.user];
                details.extend(identity.has_password.then(|| "password".into()));
                details.extend(identity.has_key.then(|| "SSH key".into()));
                details.extend((!identity.users.is_empty()).then(|| format!("used by {}", identity.users.join(", "))));
                details.extend((!identity.editable).then(|| "read-only".into()));
                details.retain(|d| !d.is_empty());
                println!("{}", visible(&format!("{}  {}  ({})", identity.id, identity.name, details.join("; "))));
            }
        }
        Some(IdentityAction::Add { name, fields }) => {
            let (password, key) = (PasswordDraft::None, KeyDraft::None);
            let mut draft = IdentityDraft { name, user: String::new(), password, key };
            fields.apply(&mut draft, &catalog.key_files(None))?;
            println!("{}", catalog.save_identity(None, &draft)?);
        }
        Some(IdentityAction::Edit { identity, name, fields }) => {
            let id = find(&identity)?;
            let mut draft = catalog.identity_draft(&id).ok_or("this identity cannot be changed")?;
            draft.name = name.unwrap_or(draft.name);
            fields.apply(&mut draft, &catalog.key_files(Some(&id)))?;
            catalog.save_identity(Some(&id), &draft)?;
        }
        Some(IdentityAction::Delete { identity }) => catalog.delete_identity(&find(&identity)?)?,
        Some(IdentityAction::Default { profile, identity, clear }) => {
            let profile = catalog.find(&profile)?;
            match identity {
                Some(identity) => {
                    let known = catalog.identities_for_group(&profile.id);
                    if known.is_empty() {
                        return Err(
                            "it is not an AWS profile that can be changed, or the vault has no identities".into()
                        );
                    }
                    catalog.set_group_identity(&profile.id, Some(&pick(&known, &identity)?.id))?;
                }
                None if clear => catalog.set_group_identity(&profile.id, None)?,
                None => match catalog.group_identity(&profile.id) {
                    Some(identity) => println!("{}", visible(&catalog.name(identity))),
                    None => println!("that of the category, if any"),
                },
            }
        }
    }
    Ok(())
}

/// The categories that can be changed, with the names of those above them.
fn categories(catalog: &Catalog) -> Vec<Named> {
    let named = catalog.category_places().into_iter().filter_map(|spots| {
        let id = spots.last()?.id.strip_prefix("category/")?.to_string();
        Some(Named { id, name: spots.into_iter().map(|s| s.name).collect::<Vec<_>>().join(" / ") })
    });
    let mut out: Vec<Named> = named.collect();
    out.sort_by_cached_key(|c| c.name.to_lowercase());
    // The default one is in every vault.
    out.dedup_by(|a, b| a.id == b.id);
    out
}

fn find_category(catalog: &Catalog, name: &str) -> Result<String, String> {
    let paths = categories(catalog);
    let last = |c: &Named| c.name.rsplit(" / ").next().unwrap_or_default().to_string();
    let short: Vec<Named> = paths.iter().map(|c| Named { id: c.id.clone(), name: last(c) }).collect();
    // The error has the whole names, to choose among those that are alike.
    Ok(pick(&short, name).or_else(|_| pick(&paths, name))?.id.clone())
}

pub fn category(catalog: &Catalog, action: Option<CategoryAction>) -> Done {
    match action {
        None => {
            for category in categories(catalog) {
                let identity = catalog.category_draft(&category.id).and_then(|d| d.identity);
                let identity = identity.map(|i| format!("  (identity: {})", catalog.name(&i))).unwrap_or_default();
                println!("{}", visible(&format!("{}  {}{identity}", category.id, category.name)));
            }
        }
        Some(CategoryAction::Add { name, parent, identity }) => {
            let parent = parent.map(|p| find_category(catalog, &p)).transpose()?;
            let known = catalog.identities_for_category(None, parent.as_deref());
            let identity = identity.map(|i| pick(&known, &i).map(|i| i.id.clone())).transpose()?;
            println!("{}", catalog.save_category(None, &CategoryDraft { name, parent, identity })?);
        }
        Some(CategoryAction::Edit { category, name, parent, top, identity, no_identity }) => {
            let id = find_category(catalog, &category)?;
            let mut draft = catalog.category_draft(&id).ok_or("this category cannot be changed")?;
            draft.name = name.unwrap_or(draft.name);
            if let Some(parent) = parent {
                draft.parent = Some(find_category(catalog, &parent)?);
            } else if top {
                draft.parent = None;
            }
            if let Some(identity) = identity {
                draft.identity = Some(pick(&catalog.identities_for_category(Some(&id), None), &identity)?.id.clone());
            } else if no_identity {
                draft.identity = None;
            }
            catalog.save_category(Some(&id), &draft)?;
        }
        Some(CategoryAction::Delete { category }) => catalog.delete_category(&find_category(catalog, &category)?)?,
        Some(CategoryAction::Move { connection, category }) => {
            let id = catalog.find(&connection)?.id;
            let mut draft = catalog.draft(&id).ok_or("this connection cannot be changed")?;
            let category = find_category(catalog, &category)?;
            if !catalog.categories_for(Some(&id)).iter().any(|c| c.id == category) {
                return Err(
                    "it cannot go there: it follows the system it is in, or the category is of another vault".into()
                );
            }
            draft.category = category;
            catalog.save(Some(&id), &draft)?;
        }
    }
    Ok(())
}

pub fn service(catalog: &Catalog, action: ServiceAction) -> Done {
    let find = |host: &str, name: &str| -> Result<_, String> {
        let services = catalog.services(host);
        let named: Vec<Named> =
            services.iter().map(|s| Named { id: s.id.clone(), name: s.draft.name.clone() }).collect();
        let id = &pick(&named, name)?.id;
        let found = services.into_iter().find(|s| s.id == *id && s.editable);
        found.ok_or_else(|| "this service cannot be changed".to_string())
    };
    match action {
        ServiceAction::List { connection } => {
            for service in catalog.services(&catalog.find(&connection)?.id) {
                let draft = service.draft;
                let how = match draft.protocol {
                    Protocol::None => String::new(),
                    Protocol::Http => format!("  http {}", draft.path),
                    Protocol::Https => format!("  https {}", draft.path),
                    Protocol::Custom => "  command of XPipe".into(),
                };
                println!("{}", visible(&format!("{}  {:>5}  {}{how}", service.id, draft.port, draft.name)));
            }
        }
        ServiceAction::Add { connection, name, port, protocol, path } => {
            let protocol = protocol.map_or(Protocol::None, Into::into);
            let draft = ServiceDraft { name, port, protocol, path: path_for(protocol, path)?.unwrap_or_default() };
            println!("{}", catalog.save_service(&catalog.find(&connection)?.id, None, &draft)?);
        }
        ServiceAction::Edit { connection, service, name, port, protocol, path } => {
            let host = catalog.find(&connection)?.id;
            let found = find(&host, &service)?;
            let mut draft = found.draft;
            draft.name = name.unwrap_or(draft.name);
            draft.port = port.unwrap_or(draft.port);
            draft.protocol = protocol.map_or(draft.protocol, Into::into);
            if let Some(path) = path_for(draft.protocol, path)? {
                draft.path = path;
            } else if draft.protocol == Protocol::None {
                draft.path.clear();
            }
            catalog.save_service(&host, Some(&found.id), &draft)?;
        }
        ServiceAction::Delete { connection, service } => {
            catalog.delete(&find(&catalog.find(&connection)?.id, &service)?.id)?;
        }
    }
    Ok(())
}

/// Only a site has a path: for the others it would be lost.
fn path_for(protocol: Protocol, path: Option<String>) -> Result<Option<String>, String> {
    match protocol {
        Protocol::None | Protocol::Custom if path.is_some() => Err("only http and https have a path".into()),
        _ => Ok(path),
    }
}
