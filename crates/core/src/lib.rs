//! Vault access, connection paths and process launching. No UI code.

mod agents;
mod askpass;
mod bridge;
mod catalog;
mod categories;
mod cleanup;
mod crypto;
mod diagnose;
mod domains;
mod edit;
mod files;
mod hop;
mod icon;
mod ide;
mod identities;
#[cfg(target_os = "macos")]
mod install;
mod json;
mod live;
mod logo;
mod many;
mod metrics;
mod opener;
mod operate;
mod password;
mod paths;
#[cfg(windows)]
mod private;
mod process;
mod quote;
mod repo;
mod script;
mod services;
mod ssh_config;
mod sso;
mod store;
mod sync;
mod team;
mod terminal;
mod tree;
mod tunnel;
mod vault;
mod workspace;

pub use agents::{AgentsError, Approval, Permission, Record, Request};
pub use askpass::{Answer, AskpassError, VARIABLE as ASKPASS_VARIABLE, answer as askpass};
pub use bridge::{BridgeError, bridge_agent, relay_agent, unbridge_agent};
pub use catalog::{Catalog, Item, Kind, LookupError, Named, ResolveError, State};
pub use categories::CategoryDraft;
pub use cleanup::{Stale, Why};
pub use diagnose::{Failure, Reason, Step, check, steps};
pub use edit::{Draft, EditError, LoginDraft, SshDraft};
pub use files::{
    Edit, Expected, FileEntry, FileKind, Files, FilesError, Listing, Progress, Start, copy_dir, copy_file, editors,
    pick, read_text, sort_by_name, write_text,
};
pub use hop::{Hop, Route};
pub use icon::{IconError, Png, file_icon, repository_icon, site_icon};
pub use ide::{Ide, ides};
pub use identities::{IdentityDraft, IdentityInfo, KeyDraft, PasswordDraft};
#[cfg(target_os = "macos")]
pub use install::{InstallError, install_command};
pub use live::{LiveError, cancel_refreshes, refresh};
pub use logo::Logos;
pub use many::{AskError, Reply, ask, ask_all};
pub use metrics::{Amount, Meter, Metrics, Monitor};
pub use opener::{Opener, Terminal, terminals};
pub use operate::{Action, LOG_LINES, Log};
pub use password::{KEYRING, PasswordError, forget as forget_password, store as store_password};
pub use paths::PathsError;
#[cfg(target_os = "macos")]
pub use process::adopt_path;
pub use repo::{
    Difference, Location, Origin as ProjectOrigin, Project, RepoError, Repository, compare, distributions, has_origins,
    link_folder, origins,
};
pub use script::{Entrance, Script, visible};
pub use services::{PortService, Protocol, ServiceDraft};
pub use sso::is_signing_in;
pub use sync::{Conflict, Outcome, Side, SyncError, clone, connect, create_team, remote_url, sync};
pub use team::{Mapped, Part, Publication, SharedPassword, SharedState, TeamError};
pub use terminal::{
    LAST_WINDOW, TerminalError, clone_in_terminal, launch, open_in_terminal, run_here, run_in_terminal,
    shared_window_settings,
};
pub use tree::{Branch, Role, Spot, add_empty, tree};
pub use tunnel::{Port, Tunnel, TunnelError, declared_ports, page, web_page};
pub use vault::{Vault, VaultError};
pub use workspace::{Language, Settings, Workspace, WorkspaceError, has_xpipe, running_agents, xpipe_dir};
