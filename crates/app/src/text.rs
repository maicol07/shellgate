//! Interface text for values that come from the core.

use crate::ui::icons::{Glyph, glyphs};
use gpui::SharedString;
use shellgate_core::{
    Action, AskError, BridgeError, Difference, EditError, Failure, FilesError, IconError, Kind, LiveError, Reason,
    RepoError, ResolveError, Role, SyncError, TeamError, TunnelError,
};

pub fn kind(kind: Kind) -> SharedString {
    match kind {
        Kind::Server => tr!("SSH servers"),
        Kind::Container => tr!("Containers"),
        Kind::Service => tr!("Stacks and services"),
        Kind::Kubernetes => tr!("Kubernetes"),
        Kind::Aws => tr!("AWS"),
        Kind::Local => tr!("This PC"),
        Kind::Shell => tr!("Shell environments"),
        Kind::Other => tr!("Other"),
    }
}

/// What a line that holds others is, and how many there are in it.
pub fn holds(role: Option<Role>, containers: usize, count: usize) -> String {
    let name = role.map(|role| match role {
        Role::Stack => tr!("Swarm stack"),
        Role::Service => tr!("Swarm service"),
        Role::Compose => tr!("Compose project"),
    });
    let inside = match (role, containers, count) {
        (Some(_), 0, _) | (None, _, 0) => None,
        (Some(_), 1, _) => Some(tr!("1 container")),
        (Some(_), n, _) => Some(tr!("%{count} containers", count = n)),
        (None, _, n) => Some(tr!("%{count} inside", count = n)),
    };
    name.into_iter().chain(inside).collect::<Vec<_>>().join(" · ")
}

/// What the detail of an item of this kind is.
pub fn detail(kind: Kind) -> SharedString {
    match kind {
        Kind::Container => tr!("Image or node"),
        Kind::Kubernetes => tr!("Namespace"),
        Kind::Service => tr!("Image"),
        _ => tr!("Address"),
    }
}

pub fn blocked(error: &ResolveError) -> SharedString {
    match error {
        ResolveError::Unsupported(kind) => tr!("Connections of type %{kind} cannot be opened yet.", kind = kind),
        ResolveError::UnsupportedOption(option) => {
            tr!("It uses a setting that is not supported yet: %{option}.", option = tr!(*option))
        }
        ResolveError::MissingReference => tr!("It depends on a connection that is missing or unreadable."),
        ResolveError::Cycle => tr!("The connections it depends on form a loop."),
        ResolveError::NoAddress => tr!("Its address is not known yet: refresh first."),
        ResolveError::Stopped => tr!("It is not running."),
        ResolveError::NoNode(node) => tr!("It runs on node %{node}, which no SSH connection reaches.", node = node),
        ResolveError::NoShell => tr!("This is a set of containers: open one of them."),
        ResolveError::Unmapped(name) => {
            tr!("The team asks for the identity “%{name}”: choose what it is on this PC.", name = name)
        }
        ResolveError::OnlyFiles => tr!("It is a bucket: it has files, but no shell."),
        ResolveError::OtherVault => tr!("It depends on a connection of another vault."),
        ResolveError::Unsafe(field) => {
            tr!("It contains characters that are not allowed: %{field}.", field = tr!(*field))
        }
    }
}

pub fn live_error(error: &LiveError) -> SharedString {
    match error {
        LiveError::Resolve(error) => blocked(error),
        LiveError::Timeout => tr!("No answer in time."),
        LiveError::SignIn => tr!("Nobody signed in to AWS in the browser."),
        LiveError::Cancelled => tr!("Cancelled."),
        LiveError::Start { program, .. } => tr!("Cannot start %{program}: is it installed?", program = program),
        LiveError::Failed(reason) if reason.starts_with("Host key verification failed") => {
            tr!("The key of the server is new or has changed: open a terminal to verify it.")
        }
        _ => error.to_string().into(),
    }
}

pub fn files_error(error: &FilesError) -> SharedString {
    match error {
        FilesError::Resolve(error) => blocked(error),
        FilesError::Live(error) => live_error(error),
        FilesError::Timeout => tr!("No answer in time."),
        FilesError::Exists => tr!("It already exists."),
        FilesError::Changed => tr!("It has changed in the meantime."),
        FilesError::Incomplete => tr!("The transfer stopped before the end."),
        FilesError::Cancelled => tr!("Cancelled"),
        FilesError::Unsupported(what) => tr!("This is not possible here: %{what}.", what = tr!(*what)),
        FilesError::BadName(name) => {
            if cfg!(windows) {
                tr!("Windows does not accept the name “%{name}”.", name = name)
            } else {
                tr!("The name “%{name}” cannot be used on this system.", name = name)
            }
        }
        FilesError::Local { .. } | FilesError::Failed(_) | FilesError::Terminal(_) | FilesError::Paths(_) => {
            error.to_string().into()
        }
    }
}

pub fn action(action: Action) -> SharedString {
    match action {
        Action::Start => tr!("Start"),
        Action::Stop => tr!("Stop"),
        Action::Restart => tr!("Restart"),
        Action::Update => tr!("Update image"),
        Action::Scale(_) => tr!("Scale"),
    }
}

pub fn action_glyph(action: Action) -> Glyph {
    match action {
        Action::Start => glyphs::POWER_BUTTON,
        Action::Stop => glyphs::STOP,
        Action::Restart => glyphs::REFRESH,
        Action::Update => glyphs::CLOUD_DOWNLOAD,
        Action::Scale(_) => glyphs::MULTI_SELECT,
    }
}

/// Words of AWS, Kubernetes and Docker. The others are shown as they are.
pub fn state(state: &str) -> SharedString {
    match state.to_lowercase().as_str() {
        "running" => tr!("Running"),
        "stopped" | "exited" => tr!("Stopped"),
        "stopping" | "shutting-down" => tr!("Stopping"),
        "pending" | "starting" | "preparing" | "restarting" => tr!("Starting"),
        "paused" => tr!("Paused"),
        "succeeded" => tr!("Completed"),
        "failed" => tr!("Failed"),
        "missing" | "terminated" => tr!("No longer exists"),
        _ => state.to_string().into(),
    }
}

pub fn sync_error(error: &SyncError) -> SharedString {
    match error {
        SyncError::Timeout { .. } => tr!("The repository does not answer: the SSH agent may be locked."),
        SyncError::NotAVault => tr!("The repository does not contain an XPipe vault."),
        SyncError::UnsupportedVersion(version) => {
            tr!("The vault has format %{version}, which this version cannot write.", version = version)
        }
        SyncError::Unmergeable(file) => tr!("Changed on both sides and impossible to merge: %{file}.", file = file),
        SyncError::Secret { name, what } => {
            tr!("Nothing was sent to the team: “%{name}” contains %{what}.", name = name, what = tr!(*what))
        }
        SyncError::AlreadyAVault => tr!("This repository already contains a vault: add it as a vault."),
        SyncError::NotEmpty => tr!("This repository is not empty: a vault can only go in a new one."),
        SyncError::Git { step, message } => format!("git {step}: {message}").into(),
        SyncError::Start(_) | SyncError::Lock(_) | SyncError::Paths(_) => error.to_string().into(),
    }
}

pub fn team_error(error: &TeamError) -> SharedString {
    match error {
        TeamError::NotShareable => tr!("Only SSH connections can be shared with a team."),
        TeamError::AlreadyShared => tr!("It is already in the vault of a team."),
        TeamError::Gateway => tr!("Its gateway is not an SSH connection of the vault."),
        TeamError::Secret(what) => tr!("It contains %{what}.", what = tr!(*what)),
        TeamError::Resolve(error) => blocked(error),
        TeamError::Edit(error) => edit_error(error),
        TeamError::Marker => error.to_string().into(),
    }
}

pub fn edit_error(error: &EditError) -> SharedString {
    match error {
        EditError::ReadOnly => tr!("This entry is read-only."),
        EditError::Encrypted => tr!("This entry is encrypted and cannot be edited yet."),
        EditError::Invalid("reference") => {
            tr!(
                "The reference to 1Password must be like op://vault/item/field, with only letters, digits, spaces and - _ ."
            )
        }
        EditError::Invalid(field) => {
            let field = match *field {
                "name" => tr!("Name"),
                "tag" => tr!("Tags"),
                "host name" => tr!("Host"),
                "port" => tr!("Port"),
                "path" => tr!("Path"),
                "protocol" => tr!("Protocol"),
                "password" => tr!("Password"),
                "key" => tr!("Key name"),
                "public key" => tr!("Public key"),
                "key file" => tr!("Key file"),
                "passphrase" => tr!("Passphrase"),
                _ => tr!("User"),
            };
            tr!("%{field}: empty, or with characters that are not allowed.", field = field)
        }
        EditError::Loop => tr!("The chosen gateway would lead back to this connection."),
        EditError::Personal => tr!("A connection of a team names an identity of the team, not a user."),
        EditError::OtherVault => tr!("The gateway or the identity is in another vault."),
        EditError::DefaultCategory => tr!("The default category cannot be moved or deleted."),
        EditError::InsideItself => tr!("A category cannot go inside itself."),
        EditError::NoOtherCategory => tr!("The vault has no other category for the connections of this one."),
        EditError::OtherKey => {
            tr!("The vault has entries under another key: set the passwords of its identities in XPipe.")
        }
        EditError::InUse(names) => tr!("Other entries use it: %{names}.", names = names.join(", ")),
        EditError::File { .. } | EditError::Malformed(_) | EditError::Paths(_) => error.to_string().into(),
    }
}

pub fn repo_error(error: &RepoError) -> SharedString {
    match error {
        RepoError::Address => {
            tr!("This is not the address of a repository on a server, such as https://github.com/owner/name.")
        }
        RepoError::NotARepository(folder) => tr!("%{folder} is not inside a git repository.", folder = folder),
        RepoError::NoRemote(folder) => tr!("The repository in %{folder} has no remote on a server.", folder = folder),
        RepoError::Different { linked, found } => {
            tr!("The folder contains %{found}, but the link is to %{linked}.", found = found, linked = linked)
        }
        RepoError::Timeout => tr!("No answer in time."),
        RepoError::Edit(error) => edit_error(error),
        _ => error.to_string().into(),
    }
}

pub fn tunnel_error(error: &TunnelError) -> SharedString {
    match error {
        TunnelError::Resolve(error) => blocked(error),
        TunnelError::InUse(port) => tr!("Port %{port} of this PC is already in use.", port = port),
        TunnelError::NotPublished(port) => {
            tr!("Port %{port} is not published, and nothing here can reach it.", port = port)
        }
        TunnelError::Unsupported => tr!("A tunnel cannot cross these systems yet."),
        TunnelError::Timeout => tr!("No answer in time."),
        _ => error.to_string().into(),
    }
}

pub fn ask_error(error: &AskError) -> SharedString {
    match error {
        AskError::Resolve(error) => blocked(error),
        AskError::Timeout => tr!("No answer in time: the command may still be running there."),
        _ => error.to_string().into(),
    }
}

pub fn icon_error(error: &IconError) -> SharedString {
    match error {
        IconError::Address => tr!("This is not the address of a site."),
        IconError::NotFound => tr!("No icon that can be shown was found there."),
        IconError::NotPublic => tr!("The providers of logos only know the sites of the Internet."),
        IconError::TooLarge => tr!("The image is too large: at most 2 MB."),
        IconError::File(error) => tr!("Cannot read the image: %{error}", error = error),
        IconError::Timeout => tr!("No answer in time."),
        IconError::Edit(error) => edit_error(error),
        IconError::Failed(_) => error.to_string().into(),
    }
}

pub fn bridge_error(error: &BridgeError) -> SharedString {
    match error {
        BridgeError::NoSystemd(name) => {
            tr!("%{name} does not use systemd, which has to listen for the agent.", name = name)
        }
        BridgeError::Timeout => tr!("No answer in time."),
        _ => error.to_string().into(),
    }
}

pub fn difference(difference: Difference) -> SharedString {
    match difference {
        Difference::Unknown => tr!("It runs a commit that the clone does not have: fetch first."),
        Difference::Commits { only_running: 0, only_local: 0 } => tr!("It runs the same commit as the clone."),
        Difference::Commits { only_running, only_local } => tr!(
            "Commits only in what is running: %{running}. Only in the clone: %{local}.",
            running = only_running,
            local = only_local
        ),
    }
}

pub fn failure(failure: &Failure) -> SharedString {
    match failure.reason {
        Reason::UnknownName => tr!("The host name does not exist."),
        Reason::Unreachable => tr!("The system does not answer."),
        Reason::NoHandshake => tr!("It accepts connections but does not answer as an SSH server."),
        Reason::HostKey => tr!("The key of the server is new or has changed: open a terminal to verify it."),
        Reason::AgentSilent => tr!("The SSH agent does not answer: it may be locked or waiting for an approval."),
        Reason::AgentMissing => tr!("The SSH agent is not running."),
        Reason::AgentRefused => tr!("The SSH agent refused to use the key."),
        Reason::Denied => tr!("The server denied access."),
        Reason::Stopped => tr!("It is not running."),
        Reason::Timeout => tr!("No answer in time."),
        Reason::Other => tr!("This step failed."),
    }
}

/// A field of the vault files.
pub fn field_name(field: &str) -> SharedString {
    match field {
        "name" => tr!("name"),
        "tags" => tr!("tags"),
        "notes" => tr!("notes"),
        "host" => tr!("host"),
        "port" => tr!("port"),
        "gateway" => tr!("gateway"),
        "categoryUuid" => tr!("category"),
        _ if field.starts_with("identity") => tr!("sign-in"),
        _ => field.to_string().into(),
    }
}

pub fn ago(seconds: u64) -> SharedString {
    match seconds {
        0..60 => tr!("just now"),
        60..3600 => tr!("%{count} min ago", count = seconds / 60),
        3600..86_400 => tr!("%{count} h ago", count = seconds / 3600),
        86_400..172_800 => tr!("yesterday"),
        _ => tr!("%{count} days ago", count = seconds / 86_400),
    }
}
