//! Vault access, connection paths and process launching. No UI code.

mod catalog;
mod crypto;
mod hop;
mod paths;
mod quote;
mod ssh_config;
mod store;
mod terminal;
mod vault;

pub use catalog::{Catalog, Item, Kind, LookupError, ResolveError};
pub use hop::{Hop, Route};
pub use paths::PathsError;
pub use terminal::{TerminalError, launch, open_in_terminal};
pub use vault::{Vault, VaultError, vault_dir};
