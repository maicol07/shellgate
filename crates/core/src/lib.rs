//! Vault access, connection paths and process launching. No UI code.

mod catalog;
mod crypto;
mod hop;
mod json;
mod paths;
mod process;
mod quote;
mod ssh_config;
mod store;
mod sync;
mod terminal;
mod vault;

pub use catalog::{Catalog, Item, Kind, LookupError, ResolveError};
pub use hop::{Hop, Route};
pub use paths::PathsError;
pub use sync::{Conflict, Outcome, Side, SyncError, clone, remote_url, sync};
pub use terminal::{TerminalError, launch, open_in_terminal};
pub use vault::{Vault, VaultError, vault_dir};
