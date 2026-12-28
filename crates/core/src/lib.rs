//! Vault access, connection paths and process launching. No UI code.

mod askpass;
mod catalog;
mod crypto;
mod diagnose;
mod edit;
mod hop;
mod json;
mod password;
mod paths;
mod process;
mod quote;
mod ssh_config;
mod store;
mod sync;
mod terminal;
mod vault;
mod workspace;

pub use askpass::{Answer, AskpassError, VARIABLE as ASKPASS_VARIABLE, answer as askpass};
pub use catalog::{Catalog, Item, Kind, LookupError, Named, ResolveError};
pub use diagnose::{Failure, Reason, Step, check, steps};
pub use edit::{Draft, EditError, LoginDraft, SshDraft};
pub use hop::{Hop, Route};
pub use password::{KEYRING, PasswordError, forget as forget_password, store as store_password};
pub use paths::PathsError;
pub use sync::{Conflict, Outcome, Side, SyncError, clone, remote_url, sync};
pub use terminal::{TerminalError, launch, open_in_terminal};
pub use vault::{Vault, VaultError};
pub use workspace::{Settings, Workspace, WorkspaceError, running_agents, xpipe_dir};
