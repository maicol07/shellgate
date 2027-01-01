mod manage;
mod mcp;
mod tui;

use std::{
    error::Error,
    io::{BufRead, BufReader, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use clap::{Parser, Subcommand};
use shellgate_core::{
    ASKPASS_VARIABLE, Action as Operation, Answer, Catalog, Conflict, Difference, Entrance, Expected, FileKind, Files,
    Item, KEYRING, LAST_WINDOW, Location, Log, Mapped, Named, Outcome, Permission, Progress, Project, Publication,
    Record, Reply, RepoError, Repository, Settings, SharedPassword, SharedState, Side, Stale, Tunnel, Why, Workspace,
    ask_all, askpass, bridge_agent, check, clone, compare, connect, copy_dir, copy_file, create_team, declared_ports,
    file_icon, forget_password, ides, is_signing_in, launch, link_folder, open_in_terminal, origins, page, refresh,
    relay_agent, repository_icon, run_here, site_icon, steps, store_password, sync, unbridge_agent, visible, web_page,
};

/// Opens a page with the browser of the user.
const BROWSER: &str = if cfg!(windows) { "explorer.exe" } else { "/usr/bin/open" };
const CONSOLE: &str = if cfg!(windows) { "CONOUT$" } else { "/dev/tty" };

/// Opens shells on remote and nested systems. Without a command, it starts the interface for this terminal.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// XPipe vault to read, without changing it, instead of a workspace
    #[arg(long, conflicts_with = "workspace")]
    vault: Option<PathBuf>,
    /// Workspace to use instead of the active one
    #[arg(long, short)]
    workspace: Option<String>,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// List connections
    Ls {
        /// Show only connections whose name, group, tags, public IP or site contain this text
        filter: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Open a connection in a new tab or window of the terminal chosen in the settings
    Open {
        /// Name, part of the name, or id
        connection: String,
        #[command(flatten)]
        entrance: As,
    },
    /// Open a connection here, or run a command in it
    Exec {
        /// Name, part of the name, or id
        connection: String,
        #[command(flatten)]
        entrance: As,
        /// Command to run instead of a shell
        #[arg(last = true, conflicts_with = "shell")]
        command: Vec<String>,
    },
    /// Ask AWS, Kubernetes and Docker what they contain now
    Refresh {
        /// Only the sources whose name contains this text
        source: Option<String>,
    },
    /// Follow the log of a connection: containers, pods, services, or journald on a system
    Logs {
        /// Name, part of the name, or id
        connection: String,
        /// Show only the lines that contain this text
        #[arg(long, short)]
        filter: Option<String>,
        /// Only this systemd unit
        #[arg(long, short)]
        unit: Option<String>,
    },
    /// Start an instance, a container or a Compose project
    Start(Target),
    /// Stop an instance, a container or a Compose project
    Stop(Target),
    /// Restart an instance, a container, a Compose project or a Swarm service
    Restart(Target),
    /// Download the image of a Swarm service again and replace its tasks
    Update(Target),
    /// Change the number of tasks of a Swarm service
    Scale {
        count: u32,
        #[command(flatten)]
        target: Target,
    },
    /// Reach a port of a connection from this PC, until Ctrl+C. Without a port, list those known
    Tunnel {
        /// Name, part of the name, or id
        connection: String,
        port: Option<u16>,
        /// Port of this PC, instead of the same one or a free one
        #[arg(long, requires = "port")]
        local: Option<u16>,
        /// Open it in the browser
        #[arg(long, requires = "port")]
        browse: bool,
        /// Remember the port in the vault, without opening it
        #[arg(long, requires = "port")]
        save: bool,
        /// Forget a remembered port
        #[arg(long, requires = "port", conflicts_with = "save")]
        forget: bool,
    },
    /// Run a script of the vault on a connection. Without names, list the scripts
    Run {
        /// Name, part of the name, or id
        script: Option<String>,
        /// Name, part of the name, or id
        #[arg(requires = "script")]
        connection: Option<String>,
        /// Confirm that you have read the text
        #[arg(long)]
        yes: bool,
        /// Run only the text that the app has shown, by its digest
        #[arg(long, hide = true, conflicts_with = "yes")]
        approved: Option<String>,
        /// Wait for Enter at the end
        #[arg(long)]
        wait: bool,
    },
    /// Run a line of shell on several connections at once, and show the answers one after the other
    Each {
        /// Names, parts of the names, or ids
        #[arg(required = true)]
        connections: Vec<String>,
        /// Confirm on production systems
        #[arg(long)]
        yes: bool,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Open the terminal, the IDE and the saved ports of a connection together, until Ctrl+C
    Env {
        /// Name, part of the name, or id
        connection: String,
    },
    /// Choose the icon of a connection, or of something else of the vault
    Icon {
        /// Name, part of the name, or id
        connection: String,
        /// What the name is of
        #[arg(long, value_enum, default_value = "connection")]
        of: manage::IconOf,
        /// A site that has the icon, instead of the linked repository
        #[arg(long)]
        site: Option<String>,
        /// An image of this PC
        #[arg(long, conflicts_with = "site")]
        file: Option<PathBuf>,
        /// Go back to the usual icon
        #[arg(long, conflicts_with_all = ["site", "file"])]
        clear: bool,
    },
    #[cfg_attr(not(windows), command(hide = true))]
    /// Use the SSH agent of Windows inside WSL. Without a distribution, list those that have it
    WslAgent {
        distribution: Option<String>,
        /// Go back to how it was. Without a distribution, in all of them
        #[arg(long)]
        remove: bool,
    },
    /// What WSL starts for each request
    #[command(hide = true)]
    AgentRelay,
    /// List the files of a directory
    Dir {
        /// `connection:/path`, or a path of this PC
        path: String,
        /// Use sudo, which must not need a password
        #[arg(long)]
        sudo: bool,
    },
    /// Copy a file or a directory between any two systems
    Cp {
        /// `connection:/path`, or a path of this PC
        from: String,
        /// The same. With a slash at the end, the directory to copy into
        to: String,
        /// Copy a directory, which must not exist there yet
        #[arg(long, short)]
        recursive: bool,
        /// Replace a file that already exists
        #[arg(long)]
        force: bool,
        /// Use sudo on the remote systems, which must not need a password
        #[arg(long)]
        sudo: bool,
        /// Confirm writing to a production system
        #[arg(long)]
        yes: bool,
    },
    /// Show the repository of a project and its clone on this PC, or link them
    Repo {
        /// Name, part of the name, or id
        connection: String,
        /// Address of the repository, on GitHub, GitLab or any server
        url: Option<String>,
        /// Use an existing clone, and link its `origin` if there is no link yet
        #[arg(long, conflicts_with_all = ["url", "remove"])]
        folder: Option<PathBuf>,
        /// Remove the link. The clone stays
        #[arg(long, conflicts_with = "url")]
        remove: bool,
    },
    /// Clone the repository of a project, unless this PC already has a clone
    Clone {
        /// Name, part of the name, or id
        connection: String,
        /// Folder to clone into, also as `\\wsl.localhost\distribution\folder`
        #[arg(long)]
        into: Option<PathBuf>,
        /// Then open it in this IDE
        #[arg(long)]
        ide: Option<String>,
    },
    /// Open the clone of a project in an IDE
    Code {
        /// Name, part of the name, or id
        connection: String,
        /// Name, or part of the name, instead of the last one used
        #[arg(long)]
        ide: Option<String>,
    },
    /// List the entries of the vault that probably lead nowhere, without deleting them
    Cleanup,
    /// Test each step to a connection and tell which one fails
    Check {
        /// Name, part of the name, or id
        connection: String,
    },
    /// Send and receive the changes of the vaults of the workspace
    Sync {
        /// For fields changed on both sides, keep the value of this side
        #[arg(long, value_name = "SIDE")]
        prefer: Option<Prefer>,
    },
    /// List workspaces, or change them
    Workspace {
        #[command(subcommand)]
        action: Option<WorkspaceAction>,
    },
    /// List the teams and the identities they ask for, or share connections with a team.
    /// To join one: shellgate workspace add
    Team {
        #[command(subcommand)]
        action: Option<TeamAction>,
    },
    /// List the identities of the vault, or change them
    Identity {
        #[command(subcommand)]
        action: Option<manage::IdentityAction>,
    },
    /// List the categories of the vault, or change them
    Category {
        #[command(subcommand)]
        action: Option<manage::CategoryAction>,
    },
    /// List the services of a connection, or change them
    Service {
        #[command(subcommand)]
        action: manage::ServiceAction,
    },
    /// Choose where the password of an identity comes from on this PC
    Password {
        /// Name of the identity, or of a connection with its own login
        identity: String,
        /// `op://` reference to read with the 1Password CLI, instead of the system keyring
        #[arg(long, conflicts_with = "clear")]
        op: Option<String>,
        /// Forget the choice and the saved password
        #[arg(long)]
        clear: bool,
    },
    /// The same as no command
    #[command(hide = true)]
    Tui,
    /// Serve the connections enabled for AI agents through MCP, on the standard input and output
    Mcp,
    /// Enable a connection for AI agents. Without a connection, list those enabled and what the agents did
    Agents {
        /// Name, part of the name, or id
        connection: Option<String>,
        /// Hide it from the agents again
        #[arg(long, requires = "connection")]
        remove: bool,
        /// What to do with the connections you said nothing about. Those of the teams stay hidden
        #[arg(long, value_enum, conflicts_with = "connection")]
        default: Option<Visibility>,
    },
    /// Write the vault's SSH hosts to a file that ~/.ssh/config can include
    SshConfig,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Visibility {
    Show,
    Hide,
}

/// How to enter a system other than Windows.
#[derive(clap::Args)]
struct As {
    /// Enter as root with sudo
    #[arg(long)]
    sudo: bool,
    /// Shell to start instead of the usual one
    #[arg(long)]
    shell: Option<String>,
}

impl From<As> for Entrance {
    fn from(As { sudo, shell }: As) -> Self {
        Self { sudo, shell }
    }
}

#[derive(clap::Args)]
struct Target {
    /// Name, part of the name, or id
    connection: String,
    /// Confirm on a production system
    #[arg(long)]
    yes: bool,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Prefer {
    Local,
    Remote,
}

#[derive(Subcommand)]
enum WorkspaceAction {
    /// Create a workspace, or add a vault repository to an existing one
    Add {
        name: String,
        /// Address of the git repository of an XPipe vault
        remote: String,
        /// Also show what the local XPipe does not synchronize
        #[arg(long)]
        xpipe: bool,
    },
    /// Create a workspace with a new vault, empty and only on this PC
    Create { name: String },
    /// Put the vault of the active workspace, which is only on this PC, in an empty git repository
    Connect {
        /// Address of the repository. The key of the vault goes in it: who can read it can decrypt the passwords
        remote: String,
        /// Send it, knowing that
        #[arg(long)]
        yes: bool,
    },
    /// Make a workspace the active one
    Use { name: String },
}

#[derive(Subcommand)]
enum TeamAction {
    /// Make the vault of a team in an empty git repository, and add it to the workspace
    Create {
        name: String,
        /// Address of the repository: who can read it sees the names and the addresses of what is shared
        remote: String,
    },
    /// Show what the team would see of an SSH connection, and share it with --yes
    Share {
        /// Name, part of the name, or id
        connection: String,
        /// Name of the team, when there are several
        #[arg(long)]
        team: Option<String>,
        /// Share it, after reading the preview
        #[arg(long)]
        yes: bool,
    },
    /// Add an identity that the connections of a team can ask for
    AddIdentity {
        name: String,
        /// Name of the team, when there are several
        #[arg(long)]
        team: Option<String>,
        /// Where 1Password has its password, as `op://vault/item/field`. The team sees it
        #[arg(long)]
        reference: Option<String>,
    },
    /// Change where 1Password has the password of an identity of a team
    #[command(group = clap::ArgGroup::new("where").required(true))]
    Reference {
        name: String,
        /// `op://vault/item/field`
        #[arg(group = "where")]
        reference: Option<String>,
        /// The team no longer shares it
        #[arg(long, group = "where")]
        clear: bool,
    },
    /// Delete an identity of a team that no connection asks for
    DeleteIdentity { name: String },
    /// Read which password a team shares for an identity, and which systems receive it, and approve it for this PC
    Approve { name: String },
    /// Say what an identity of a team is on this PC
    #[command(group = clap::ArgGroup::new("what").required(true))]
    Identity {
        name: String,
        /// Your identity, or connection, with the user name and the key to use
        #[arg(long = "as", value_name = "IDENTITY", group = "what")]
        own: Option<String>,
        /// Only a user name, with the keys of the SSH agent
        #[arg(long, group = "what")]
        user: Option<String>,
        /// Forget the choice
        #[arg(long, group = "what")]
        clear: bool,
    },
}

fn main() -> ExitCode {
    let result = match (std::env::var(ASKPASS_VARIABLE), std::env::args().nth(1)) {
        (Ok(request), Some(prompt)) => answer_ssh(&request, &prompt),
        _ => run(Cli::parse()),
    };
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("shellgate: {}", visible(&error.to_string()));
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode, Box<dyn Error>> {
    let command = cli.command.unwrap_or(Action::Tui);
    match command {
        Action::AgentRelay => return Ok(relay_agent().map(|()| ExitCode::SUCCESS)?),
        Action::WslAgent { distribution, remove } => return wsl_agent(distribution, remove),
        _ => {}
    }
    if let Action::Workspace { action } = command {
        return workspaces(action).map(|()| ExitCode::SUCCESS);
    }
    let workspace = Workspace::choose(cli.vault, cli.workspace.as_deref())?;
    if let Action::Sync { prefer } = command {
        return sync_all(&workspace, prefer);
    }
    if let Action::Team { action: Some(TeamAction::Create { name, remote }) } = &command {
        return new_team(&workspace, name, remote).map(|()| ExitCode::SUCCESS);
    }
    if let Action::Tui = command {
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            return Err("the interface needs a terminal. For the commands: shellgate --help".into());
        }
        survive_ctrl_c()?;
        return tui::run(workspace).map(|()| ExitCode::SUCCESS);
    }
    if let Action::Mcp = command {
        return mcp::serve(workspace).map(|()| ExitCode::SUCCESS);
    }
    let mut catalog = Catalog::load(&workspace)?;
    match command {
        Action::Ls { filter, json } => {
            let filter = filter.unwrap_or_default().to_lowercase();
            let mut items = catalog.items();
            items.retain(|i| matches(i, &filter));
            if json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else {
                print_table(&items);
            }
            if catalog.unreadable() > 0 {
                eprintln!("{} entries are not readable with this vault key", catalog.unreadable());
            }
        }
        Action::Open { connection, entrance } => {
            let entrance = entrance.into();
            let item = catalog.find(&connection)?;
            Entrance::apply(&entrance, catalog.route(&item.id)?)?;
            open_in_terminal(&Settings::load()?.opener(LAST_WINDOW), &workspace, &item, &entrance)?;
        }
        Action::Exec { connection, entrance, command } => {
            let item = catalog.find(&connection)?;
            let tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
            survive_ctrl_c()?;
            let status = launch(&mut catalog, &item.id, &entrance.into(), &command, tty)?;
            return Ok(ExitCode::from(status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1)));
        }
        Action::Agents { default: Some(default), .. } => {
            change_workspace(&workspace.name, |w| w.agents_see_all = default == Visibility::Show)?;
        }
        Action::Agents { connection: Some(connection), remove, .. } => {
            workspace.allow_agents(&catalog.find(&connection)?.id, !remove)?;
        }
        Action::Agents { connection: None, .. } => list_agents(&workspace, &catalog)?,
        Action::Team { action } => team(&catalog, action)?,
        Action::Check { connection } => return check_steps(&catalog, &catalog.find(&connection)?),
        Action::Refresh { source } => return refresh_all(&catalog, &source.unwrap_or_default().to_lowercase()),
        Action::Logs { connection, filter, unit } => {
            follow(&catalog, &catalog.find(&connection)?, &filter.unwrap_or_default(), unit.as_deref())?;
        }
        Action::Start(target) => act(&catalog, &target, Operation::Start)?,
        Action::Stop(target) => act(&catalog, &target, Operation::Stop)?,
        Action::Restart(target) => act(&catalog, &target, Operation::Restart)?,
        Action::Update(target) => act(&catalog, &target, Operation::Update)?,
        Action::Scale { count, target } => act(&catalog, &target, Operation::Scale(count))?,
        Action::Tunnel { connection, port, local, browse, save, forget } => {
            let id = catalog.find(&connection)?.id;
            match port {
                None => list_ports(&catalog, &id)?,
                Some(port) if save || forget => catalog.save_port(&id, port, save)?,
                Some(port) => tunnel(&catalog, &id, port, local, browse)?,
            }
        }
        Action::Run { script: Some(script), connection: Some(connection), yes, approved, wait } => {
            let status = run_script(&catalog, &script, &connection, yes, approved.as_deref());
            if wait {
                match &status {
                    Ok(code) => println!("\nThe script ended with code {code}. Press Enter to close."),
                    Err(error) => println!("\n{}. Press Enter to close.", visible(&error.to_string())),
                }
                std::io::stdin().lock().read_line(&mut String::new())?;
            }
            return status.map(ExitCode::from);
        }
        Action::Run { .. } => {
            for script in catalog.scripts() {
                let shell = script.shell.as_deref().unwrap_or("any");
                println!("{}  {} ({})", script.id, visible(&script.name), visible(shell));
            }
        }
        Action::Each { connections, yes, command } => return each(&catalog, &connections, yes, &command.join(" ")),
        Action::Env { connection } => environment(&workspace, &catalog, &catalog.find(&connection)?)?,
        Action::Icon { connection, of, site, file, clear } => {
            let id = of.find(&catalog, &connection)?;
            match (site, catalog.repository(&id)) {
                _ if clear => catalog.set_icon(&id, None)?,
                (Some(site), _) => catalog.set_icon(&id, Some(&site_icon(&site)?))?,
                _ if let Some(file) = file => catalog.set_icon(&id, Some(&file_icon(&file)?))?,
                (None, Some((repository, _))) => {
                    catalog.set_icon(&catalog.repository_owner(&id), Some(&repository_icon(repository)?))?;
                }
                (None, None) => return Err("it has no repository: add --site or --file".into()),
            }
        }
        Action::Dir { path, sudo } => {
            let (files, path, _) = place(&Arc::new(catalog), &path, sudo)?;
            let listing = files.list(&path)?;
            for file in &listing.entries {
                let mark = if file.kind == FileKind::Dir { "/" } else { "" };
                // A name from another system must not control the terminal.
                println!("{:>14}  {:12}  {}{mark}", file.size, visible(&file.owner), file.name.escape_debug());
            }
            if listing.truncated {
                eprintln!("there are more, not listed");
            }
        }
        Action::Cp { from, to, recursive, force, sudo, yes } => {
            let catalog = Arc::new(catalog);
            let ((source, from, _), (target, to, production)) =
                (place(&catalog, &from, sudo)?, place(&catalog, &to, sudo)?);
            if production && !yes {
                return Err("the target is a production system: add --yes to confirm".into());
            }
            let name = from.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default().to_string();
            let into = to.ends_with(['/', '\\']) || target.is_local() && Path::new(&to).is_dir();
            let progress = Progress::default();
            if recursive {
                let parent = source.parent(&from).unwrap_or_default();
                let into = if into { to } else { return Err("the target of a directory must end with a slash".into()) };
                for skipped in copy_dir(&source, &parent, &name, &target, &into, &progress)? {
                    eprintln!("left out: {}", skipped.escape_debug());
                }
            } else {
                let to = if into { target.place(&to, &name)? } else { to };
                let expected = if force { Expected::Anything } else { Expected::Nothing };
                copy_file(&source, &from, &target, &to, &expected, &progress)?;
            }
        }
        Action::Repo { connection, url, folder, remove } => {
            let id = catalog.find(&connection)?.id;
            if let Some(url) = url {
                catalog.link(&id, Some(&Repository::parse(&url).ok_or(RepoError::Address)?))?;
            } else if let Some(folder) = folder {
                println!("{}", link_folder(&catalog, &id, &std::path::absolute(folder)?)?.folder().display());
            } else if remove {
                catalog.link(&id, None)?;
            } else {
                show_project(&catalog, &id)?;
            }
        }
        Action::Clone { connection, into, ide } => {
            let project = project(&catalog, &connection)?;
            let into = into.map(std::path::absolute).transpose()?;
            let location = project.clone_here(into.as_deref())?;
            println!("{}", location.folder().display());
            if let Some(ide) = ide {
                open_in_ide(&project, &location, Some(&ide))?;
            }
        }
        Action::Code { connection, ide } => {
            let project = project(&catalog, &connection)?;
            let location = project.find()?.ok_or("this PC has no clone: use `shellgate clone`")?;
            open_in_ide(&project, &location, ide.as_deref())?;
        }
        Action::Cleanup => {
            catalog.listen()?;
            for Stale { item, why } in catalog.stale() {
                let why = match why {
                    Why::Gone => "no longer exists".into(),
                    Why::Duplicate(name) => format!("same as {name}"),
                    Why::Silent(_) => "silent for a long time".into(),
                };
                println!("{}", visible(&format!("{}  {} ({}): {why}", item.id, item.name, item.group)));
            }
        }
        Action::Identity { action } => manage::identity(&catalog, action)?,
        Action::Category { action } => manage::category(&catalog, action)?,
        Action::Service { action } => manage::service(&catalog, action)?,
        Action::Password { identity, op, clear } => choose_password(&catalog, &identity, op, clear)?,
        Action::Workspace { .. }
        | Action::Sync { .. }
        | Action::Tui
        | Action::Mcp
        | Action::WslAgent { .. }
        | Action::AgentRelay => {
            unreachable!("handled before the vault is read")
        }
        Action::SshConfig => {
            let file = catalog.export_hosts()?;
            println!(
                "Add this line at the top of ~/.ssh/config:\n\nInclude \"{}\"",
                file.display().to_string().replace('\\', "/")
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn list_ports(catalog: &Catalog, id: &str) -> Result<(), Box<dyn Error>> {
    for port in catalog.ports(id) {
        println!("{:>5}  {}", port.number, visible(port.service.as_deref().unwrap_or("saved")));
    }
    for port in declared_ports(catalog, id)? {
        println!("{port:>5}  declared by the container");
    }
    Ok(())
}

fn tunnel(catalog: &Catalog, id: &str, port: u16, local: Option<u16>, browse: bool) -> Result<(), Box<dyn Error>> {
    let mut tunnel = Tunnel::open(catalog, id, port, local)?;
    println!("localhost:{}", tunnel.local);
    if browse {
        let address = match catalog.service_on(id, port) {
            Some(service) => service.page(tunnel.local),
            None => Some(page(port, tunnel.local)),
        };
        match address {
            Some(address) => drop(std::process::Command::new(BROWSER).arg(address).spawn()?),
            None => println!("only XPipe opens this service, with a command"),
        }
    }
    if tunnel.is_direct() {
        println!("this PC reaches it without a tunnel");
        return Ok(());
    }
    while tunnel.is_open() {
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Err("the connection ended".into())
}

fn wsl_agent(distribution: Option<String>, remove: bool) -> Result<ExitCode, Box<dyn Error>> {
    let bridges = Settings::load()?.bridges;
    match (distribution, remove) {
        (Some(distribution), false) => {
            let socket = bridge_agent(&distribution)?;
            println!(
                "The shells that Shellgate opens in {distribution} use the agent of Windows. For the others, add this \
                 to the profile of the shell:\n\nexport SSH_AUTH_SOCK={socket}"
            );
        }
        (Some(distribution), true) => unbridge_agent(&distribution)?,
        (None, true) => bridges.keys().try_for_each(|d| unbridge_agent(d))?,
        (None, false) => bridges.iter().for_each(|(d, socket)| println!("{d}  {socket}")),
    }
    Ok(ExitCode::SUCCESS)
}

fn each(catalog: &Catalog, names: &[String], yes: bool, line: &str) -> Result<ExitCode, Box<dyn Error>> {
    let items = names.iter().map(|n| catalog.find(n)).collect::<Result<Vec<_>, _>>()?;
    let production: Vec<&str> = items.iter().filter(|i| i.production).map(|i| i.name.as_str()).collect();
    if !yes && !production.is_empty() {
        return Err(format!("production systems: {}. Add --yes to confirm", production.join(", ")).into());
    }
    let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
    let failed = AtomicBool::new(false);
    ask_all(catalog, &ids, line, |index, reply| {
        let (end, text) = match reply {
            Ok(Reply { code: Some(0), text }) => (String::new(), text),
            Ok(Reply { code, text }) => (code.map_or("  [stopped]".into(), |c| format!("  [code {c}]")), text),
            Err(error) => ("  [failed]".into(), error.to_string()),
        };
        if !end.is_empty() {
            failed.store(true, Ordering::Relaxed);
        }
        // Only one call, so that the answers do not mix.
        println!("── {}{end}\n{}\n", visible(&items[index].name), visible(text.trim_end()));
    });
    Ok(if failed.into_inner() { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

fn environment(workspace: &Workspace, catalog: &Catalog, item: &Item) -> Result<(), Box<dyn Error>> {
    catalog.route(&item.id)?;
    open_in_terminal(&Settings::load()?.opener(LAST_WINDOW), workspace, item, &Entrance::default())?;
    if catalog.repository(&item.id).is_some() {
        let project = project(catalog, &item.id)?;
        match project.find()? {
            Some(clone) => open_in_ide(&project, &clone, None)?,
            None => println!("this PC has no clone of the repository"),
        }
    }
    let mut tunnels = Vec::new();
    for port in catalog.ports(&item.id) {
        match Tunnel::open(catalog, &item.id, port.number, None) {
            Ok(tunnel) => {
                println!("port {} on localhost:{}", port.number, tunnel.local);
                let address = match catalog.service_on(&item.id, port.number) {
                    Some(service) => service.page(tunnel.local),
                    None => web_page(port.number, tunnel.local),
                };
                if let Some(page) = address {
                    std::process::Command::new(BROWSER).arg(page).spawn()?;
                }
                tunnels.push(tunnel);
            }
            Err(error) => println!("port {}: {}", port.number, visible(&error.to_string())),
        }
    }
    tunnels.retain(|t| !t.is_direct());
    while !tunnels.is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(500));
        tunnels.retain_mut(|t| t.is_open());
    }
    Ok(())
}

/// Runs a script here, and gives its exit code.
fn run_script(
    catalog: &Catalog,
    script: &str,
    connection: &str,
    yes: bool,
    approved: Option<&str>,
) -> Result<u8, Box<dyn Error>> {
    let mut scripts = catalog.scripts();
    let name = script.to_lowercase();
    match scripts.iter().any(|s| s.id == script || s.name.to_lowercase() == name) {
        true => scripts.retain(|s| s.id == script || s.name.to_lowercase() == name),
        false => scripts.retain(|s| s.name.to_lowercase().contains(&name)),
    }
    let [script] = scripts.as_slice() else {
        return Err(format!("{} scripts match \"{script}\"", scripts.len()).into());
    };
    let item = catalog.find(connection)?;
    let route = catalog.route(&item.id)?;
    let command = script.command(&route)?;
    if approved.is_some_and(|digest| digest != script.digest()) {
        return Err("the script has changed since you read it".into());
    }
    if !yes && approved.is_none() {
        println!("{}", visible(&script.text));
        let place = if item.production { ", a production system" } else { "" };
        let warning = "whoever can write in the vault can change this script";
        return Err(format!("{warning}: read the text above and add --yes to run it on {}{place}", item.name).into());
    }
    let tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    survive_ctrl_c()?;
    let status = run_here(catalog, &route, route.run_command(&command, tty))?;
    Ok(status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1))
}

fn project(catalog: &Catalog, connection: &str) -> Result<Project, Box<dyn Error>> {
    let distribution = Settings::load()?.distribution;
    Ok(Project::of(catalog, &catalog.find(connection)?.id, distribution.as_deref())?)
}

fn show_project(catalog: &Catalog, id: &str) -> Result<(), Box<dyn Error>> {
    let origins = origins(catalog, id)?;
    let Some((repository, owner)) = catalog.repository(id) else {
        println!("no repository is linked");
        for origin in origins {
            println!("  found: {}", origin.repository.url());
        }
        return Ok(());
    };
    let owner = owner.map(|o| format!("  (linked to {})", visible(&o))).unwrap_or_default();
    println!("{}{owner}", repository.url());
    let Some(clone) = Project::of(catalog, id, Settings::load()?.distribution.as_deref())?.find()? else {
        println!("no clone on this PC");
        return Ok(());
    };
    println!("clone: {}", clone.folder().display());
    let running = origins.into_iter().find(|o| o.repository.is_same(repository) && o.revision.is_some());
    if let Some(revision) = running.and_then(|o| o.revision) {
        match compare(&clone, &revision)? {
            Difference::Unknown => println!("running: {revision}, which the clone does not have"),
            Difference::Commits { only_running: 0, only_local: 0 } => println!("running: the commit of the clone"),
            Difference::Commits { only_running, only_local } => {
                println!("running: {revision}, {only_running} commits ahead of the clone and {only_local} behind");
            }
        }
    }
    Ok(())
}

fn open_in_ide(project: &Project, location: &Location, name: Option<&str>) -> Result<(), Box<dyn Error>> {
    let ides = ides();
    let wanted = name.or(project.ide.as_deref()).unwrap_or_default().to_lowercase();
    let Some(ide) = ides.iter().find(|i| i.name.to_lowercase().contains(&wanted)) else {
        let known: Vec<&str> = ides.iter().map(|i| i.name).collect();
        return Err(format!("no such IDE on this PC. There are: {}", known.join(", ")).into());
    };
    ide.open(location)?;
    Ok(project.remember_ide(ide.name)?)
}

/// The files that an argument is about, the path, and whether the system is a production one.
fn place(catalog: &Arc<Catalog>, argument: &str, sudo: bool) -> Result<(Files, String, bool), Box<dyn Error>> {
    let is_drive = argument.as_bytes().get(1) == Some(&b':') && argument.as_bytes()[0].is_ascii_alphabetic();
    match argument.split_once(":/").filter(|_| !is_drive) {
        None => Ok((Files::local(), std::path::absolute(argument)?.to_string_lossy().into_owned(), false)),
        Some((connection, path)) => {
            let item = catalog.find(connection)?;
            Ok((Files::open(catalog.clone(), &item.id, sudo)?, format!("/{path}"), item.production))
        }
    }
}

fn refresh_all(catalog: &Catalog, filter: &str) -> Result<ExitCode, Box<dyn Error>> {
    let mut sources = catalog.sources();
    sources.retain(|(id, _)| catalog.name(id).to_lowercase().contains(filter));
    let results: Vec<_> = std::thread::scope(|scope| {
        let work: Vec<_> = sources.iter().map(|(id, _)| (id, scope.spawn(|| refresh(catalog, id)))).collect();
        while work.iter().any(|(_, w)| !w.is_finished()) {
            if is_signing_in() {
                eprintln!("sign in to AWS in the browser, or press Ctrl+C to stop");
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        work.into_iter().map(|(id, work)| (id, work.join().expect("a refresh does not panic"))).collect()
    });
    let mut code = ExitCode::SUCCESS;
    for (id, result) in results {
        match result {
            Ok(()) => println!("{}: ok", catalog.name(id)),
            Err(error) => {
                code = ExitCode::FAILURE;
                println!("{}", visible(&format!("{}: {error}", catalog.name(id))));
            }
        }
    }
    Ok(code)
}

fn act(catalog: &Catalog, target: &Target, operation: Operation) -> Result<(), Box<dyn Error>> {
    let item = catalog.find(&target.connection)?;
    if item.production && operation.interrupts() && !target.yes {
        return Err(format!("{} is a production system: add --yes to confirm", item.name).into());
    }
    catalog.act(&item.id, operation)?;
    Ok(item.source.map_or(Ok(()), |source| refresh(catalog, &source))?)
}

fn follow(catalog: &Catalog, item: &Item, filter: &str, unit: Option<&str>) -> Result<(), Box<dyn Error>> {
    let log = Log::follow(catalog, &item.id, unit)?;
    let (filter, mut seen) = (filter.to_lowercase(), 0);
    loop {
        // Read before the lines, or the last ones could be lost.
        let open = log.is_open();
        let (lines, count) = log.after(seen);
        seen = count;
        for line in lines.iter().filter(|l| l.to_lowercase().contains(&filter)) {
            println!("{line}");
        }
        if !open {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn list_agents(workspace: &Workspace, catalog: &Catalog) -> Result<(), Box<dyn Error>> {
    let mut items = catalog.items();
    let allowed = catalog.agent_connections(&items)?;
    items.retain(|i| allowed.contains(&i.id));
    print_table(&items);
    for record in workspace.records(20)? {
        println!("{}", visible(&agent_action(&record)).replace('\n', " "));
    }
    Ok(())
}

fn agent_action(record: &Record) -> String {
    let outcome = match record.outcome {
        Permission::Free => "read",
        Permission::Approved => "approved",
        Permission::Refused => "refused",
        Permission::Production => "blocked, production",
    };
    let Record { time, client, tool, connection, detail, .. } = record;
    format!("{}  {outcome}  {connection}  {tool} {detail}  ({client})", tui::ago(*time))
}

fn check_steps(catalog: &Catalog, item: &Item) -> Result<ExitCode, Box<dyn Error>> {
    for step in steps(catalog, &item.id)? {
        print!("{} ... ", step.name);
        std::io::stdout().flush()?;
        if let Err(failure) = check(catalog, &item.id, &step) {
            println!("{}", visible(&failure.to_string()));
            return Ok(ExitCode::FAILURE);
        }
        println!("ok");
    }
    Ok(ExitCode::SUCCESS)
}

fn sync_all(workspace: &Workspace, prefer: Option<Prefer>) -> Result<ExitCode, Box<dyn Error>> {
    if workspace.vaults.is_empty() || workspace.only.is_some() {
        return Err("this workspace has no repository: add one with `shellgate workspace add`".into());
    }
    let mut code = ExitCode::SUCCESS;
    for dir in &workspace.vaults {
        if workspace.local_vault() == Some(dir) {
            println!("{}: only on this PC", dir.display());
            continue;
        }
        let mut outcome = sync(dir, &[])?;
        if let (Outcome::Conflicts(conflicts), Some(prefer)) = (&outcome, prefer) {
            let side = match prefer {
                Prefer::Local => Side::Local,
                Prefer::Remote => Side::Remote,
            };
            let choices: Vec<(Conflict, Side)> = conflicts.iter().map(|c| (c.clone(), side)).collect();
            outcome = sync(dir, &choices)?;
        }
        match outcome {
            Outcome::Synced { received, sent } => {
                println!("{}: received {received}, sent {sent}", dir.display());
            }
            Outcome::Conflicts(conflicts) => {
                code = ExitCode::FAILURE;
                println!("{}: changed on both sides, choose with --prefer", dir.display());
                for c in conflicts {
                    let shown = |value| Conflict::shown(value).unwrap_or_else(|| "(encrypted)".into());
                    let (local, remote) = (shown(c.local.as_ref()), shown(c.remote.as_ref()));
                    println!("  {}, {}: local {local:?}, remote {remote:?}", c.name, c.field);
                }
            }
        }
    }
    Ok(code)
}

fn workspaces(action: Option<WorkspaceAction>) -> Result<(), Box<dyn Error>> {
    let mut settings = Settings::load()?;
    match action {
        None => {
            for w in &settings.workspaces {
                println!("{} {}", if w.name == settings.active().name { "*" } else { " " }, w.name);
            }
            return Ok(());
        }
        Some(WorkspaceAction::Use { name }) => {
            settings.active = Workspace::choose(None, Some(&name))?.name;
        }
        Some(WorkspaceAction::Add { name, remote, xpipe }) => {
            let dir = settings.clone_dir(&remote)?;
            clone(&remote, &dir)?;
            settings.add_vault(&name, dir, xpipe);
        }
        Some(WorkspaceAction::Create { name }) => settings.create_vault(&name)?,
        Some(WorkspaceAction::Connect { remote, yes }) => {
            let dir = settings.active().local_vault().ok_or("the active workspace has no vault only on this PC")?;
            if !yes {
                return Err("the key of the vault goes in the repository, so whoever can read it can decrypt the \
                            passwords: if it is private, repeat with --yes"
                    .into());
            }
            return Ok(connect(&remote, dir)?);
        }
    }
    Ok(settings.save()?)
}

/// Changes the workspace as it is now on the disk.
fn change_workspace(name: &str, change: impl FnOnce(&mut Workspace)) -> Result<(), Box<dyn Error>> {
    let mut settings = Settings::load()?;
    let workspace = settings.workspaces.iter_mut().find(|w| w.name == name);
    change(workspace.ok_or("this needs a workspace, not a vault given with --vault")?);
    Ok(settings.save()?)
}

fn new_team(workspace: &Workspace, name: &str, remote: &str) -> Result<(), Box<dyn Error>> {
    let dir = Settings::load()?.clone_dir(remote)?;
    // Before the repository changes.
    change_workspace(&workspace.name, |_| ())?;
    create_team(name, remote, &dir)?;
    change_workspace(&workspace.name, |w| w.vaults.push(dir))
}

/// The one called `name`, by id or by name.
fn pick<'a>(named: &'a [Named], name: &str) -> Result<&'a Named, String> {
    let lower = name.to_lowercase();
    // A name of a team is followed by the one of the team, which can be left out.
    let is_it = |n: &&Named| {
        let known = n.name.to_lowercase();
        n.id == name || known == lower || known.strip_prefix(&lower).is_some_and(|rest| rest.starts_with(" ("))
    };
    let found: Vec<&Named> = named.iter().filter(is_it).collect();
    match found[..] {
        [one] => Ok(one),
        _ => Err(format!("{} of them are called \"{name}\". There are: {}", found.len(), names(named))),
    }
}

fn names(named: &[Named]) -> String {
    named.iter().map(|n| visible(&n.name)).collect::<Vec<_>>().join(", ")
}

/// What the team will see.
fn preview(publication: &Publication) -> String {
    let mut lines = Vec::new();
    for part in &publication.parts {
        let state = if part.is_new { "new" } else { "already shared: it will be updated" };
        lines.push(format!("{} ({state})", visible(&part.draft.name)));
        lines.extend(part.lines().into_iter().map(|(label, value)| format!("  {label}: {}", visible(&value))));
        if !part.left_out.is_empty() {
            lines.push(format!("  Left out: {}", part.left_out.join(", ")));
        }
    }
    lines.join("\n")
}

fn team(catalog: &Catalog, action: Option<TeamAction>) -> Result<(), Box<dyn Error>> {
    let name = &catalog.workspace().name;
    let teams = catalog.teams();
    match action {
        None if teams.is_empty() => println!("no teams: see shellgate team create, or shellgate workspace add"),
        None => {
            println!("teams: {}", names(&teams));
            for (identity, mapped) in catalog.team_identities() {
                let shown = match mapped {
                    None => "to choose".into(),
                    Some(Mapped::User(user)) => format!("the user {user}"),
                    Some(Mapped::Identity(id)) => catalog.name(id),
                };
                println!("  {}: {}", visible(&identity.name), visible(&shown));
            }
        }
        Some(TeamAction::Create { .. }) => unreachable!("it does not need the catalog"),
        Some(TeamAction::Share { connection, team, yes }) => {
            let team = pick_team(&teams, team.as_deref())?;
            let publication = catalog.publication(&catalog.find(&connection)?.id, &team.id)?;
            println!("{}", preview(&publication));
            if !yes {
                return Err(format!(
                    "nothing was shared: read the text above and add --yes to share it with {}",
                    team.name
                )
                .into());
            }
            change_workspace(name, |w| w.map(&publication))?;
            publication.publish()?;
            println!("shared: shellgate sync sends it");
        }
        Some(TeamAction::AddIdentity { name, team, reference }) => {
            catalog.add_team_identity(&pick_team(&teams, team.as_deref())?.id, name.trim(), reference.as_deref())?;
        }
        Some(TeamAction::Reference { name, reference, .. }) => {
            catalog.set_team_reference(&team_identity(catalog, &name)?.id, reference.as_deref())?;
        }
        Some(TeamAction::DeleteIdentity { name }) => {
            catalog.delete_team_identity(&team_identity(catalog, &name)?.id)?;
        }
        Some(TeamAction::Approve { name }) => approve_shared(catalog, &team_identity(catalog, &name)?)?,
        Some(TeamAction::Identity { name: identity, own, user, .. }) => {
            let id = team_identity(catalog, &identity)?.id;
            let mapped = match (own, user) {
                (Some(own), _) => Some(Mapped::Identity(pick(&catalog.personal_logins(), &own)?.id.clone())),
                (None, user) => user.map(Mapped::User),
            };
            change_workspace(name, |w| {
                drop(match mapped {
                    Some(mapped) => w.identities.insert(id, mapped),
                    None => w.identities.remove(&id),
                })
            })?;
        }
    }
    Ok(())
}

fn pick_team<'a>(teams: &'a [Named], name: Option<&str>) -> Result<&'a Named, String> {
    match (name, teams) {
        (Some(name), _) => pick(teams, name),
        (None, [only]) => Ok(only),
        (None, []) => Err("this workspace has no team".into()),
        (None, _) => Err(format!("choose one with --team: {}", names(teams))),
    }
}

fn team_identity(catalog: &Catalog, name: &str) -> Result<Named, String> {
    let known: Vec<Named> = catalog.team_identities().into_iter().map(|(named, _)| named).collect();
    pick(&known, name).cloned()
}

/// What the user must read before using the password that a team shares.
fn shared_text(shared: &SharedPassword) -> String {
    let mut lines = vec!["Shellgate will read this from your 1Password:".to_string()];
    lines.push(format!("  {}", visible(&shared.reference)));
    lines.push("and will give it only to these systems:".into());
    lines.extend(shared.targets.iter().map(|t| format!("  {}", visible(t))));
    lines.push("Someone in the team chose them: check that the item is the right one.".into());
    if shared.state == SharedState::Other {
        lines.push("It takes the place of the password chosen on this PC.".into());
    }
    lines.join("\n")
}

/// Asks here, instead of with an argument: what is approved is what the user has just read.
fn approve_shared(catalog: &Catalog, identity: &Named) -> Result<(), Box<dyn Error>> {
    let shared = catalog.shared_password(&identity.id).ok_or("the team shares no password for it")?;
    if shared.state == SharedState::Approved {
        println!("already approved. To stop using it: shellgate password --clear");
        return Ok(());
    }
    if shared.targets.is_empty() {
        return Err("no system can receive it yet: say first what it is with shellgate team identity".into());
    }
    if !std::io::stdin().is_terminal() {
        return Err("the approval needs a terminal".into());
    }
    println!("{}", shared_text(&shared));
    print!("Use it? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !answer.trim().eq_ignore_ascii_case("y") {
        return Err("not approved".into());
    }
    approve_password(catalog, &identity.id, &shared).map(drop)
}

/// Uses the password that a team shares, for the systems in `shared`.
fn approve_password(catalog: &Catalog, identity: &str, shared: &SharedPassword) -> Result<Settings, Box<dyn Error>> {
    let mut settings = Settings::load()?;
    let workspace = settings.workspaces.iter_mut().find(|w| w.name == catalog.workspace().name);
    let workspace = workspace.ok_or("passwords need a workspace, not a vault given with --vault")?;
    let was_here = workspace.passwords.get(identity).is_some_and(|p| p == KEYRING);
    workspace.approve(identity, shared);
    settings.save()?;
    // Nothing uses the old one any more.
    if was_here {
        forget_password(identity)?;
    }
    Ok(settings)
}

/// Where the password of an identity comes from.
enum PasswordFrom {
    Keyring(String),
    /// An `op://` reference.
    OnePassword(String),
    /// Asked every time.
    Nowhere,
}

fn choose_password(catalog: &Catalog, name: &str, op: Option<String>, clear: bool) -> Result<(), Box<dyn Error>> {
    let mut named: Vec<Named> = catalog.identities();
    named.extend(catalog.gateways());
    let identity = pick(&named, name)?;
    let from = match op {
        _ if clear => PasswordFrom::Nowhere,
        Some(reference) => PasswordFrom::OnePassword(reference),
        None => PasswordFrom::Keyring(rpassword::prompt_password(format!("Password for {}: ", identity.name))?),
    };
    let targets = set_password(catalog, &identity.id, from)?;
    if !clear {
        println!("Only these systems will receive it. For new ones, run this command again:");
        targets.iter().for_each(|t| println!("  {t}"));
    }
    Ok(())
}

/// Gives the systems that will receive the password.
fn set_password(catalog: &Catalog, identity: &str, from: PasswordFrom) -> Result<Vec<String>, Box<dyn Error>> {
    let mut settings = Settings::load()?;
    let workspace = settings.workspaces.iter_mut().find(|w| w.name == catalog.workspace().name);
    let workspace = workspace.ok_or("passwords need a workspace, not a vault given with --vault")?;
    let source = match from {
        PasswordFrom::Nowhere => {
            workspace.forget_password(identity);
            forget_password(identity)?;
            settings.save()?;
            return Ok(Vec::new());
        }
        PasswordFrom::OnePassword(reference) if !reference.starts_with("op://") => {
            return Err("the reference must start with op://".into());
        }
        PasswordFrom::OnePassword(reference) => reference,
        PasswordFrom::Keyring(password) => {
            store_password(identity, &password)?;
            KEYRING.into()
        }
    };
    let targets = catalog.password_targets(identity);
    workspace.passwords.insert(identity.into(), source);
    workspace.password_targets.insert(identity.into(), targets.clone());
    settings.save()?;
    Ok(targets)
}

/// Ctrl+C in a shell of Windows reaches every program of the terminal: it is for the shell, not for this one.
fn survive_ctrl_c() -> Result<(), ctrlc::Error> {
    ctrlc::set_handler(|| {})
}

/// `ssh` reads the answer from the standard output, so the question goes to the console.
fn answer_ssh(request: &str, prompt: &str) -> Result<ExitCode, Box<dyn Error>> {
    let answer = match askpass(request, prompt)? {
        Answer::Password(password) => password,
        Answer::Refuse => return Ok(ExitCode::FAILURE),
        Answer::AskUser if prompt.to_lowercase().trim_end().ends_with(':') && !prompt.contains("yes/no") => {
            rpassword::prompt_password(prompt)?
        }
        Answer::AskUser => {
            write!(std::fs::OpenOptions::new().write(true).open(CONSOLE)?, "{prompt}")?;
            if std::env::var("SSH_ASKPASS_PROMPT").is_ok_and(|p| p == "none") {
                // A security key waits for a touch; `ssh` stops this process after it.
                loop {
                    std::thread::park();
                }
            }
            let mut line = String::new();
            BufReader::new(std::fs::OpenOptions::new().read(true).write(true).open("CONIN$")?).read_line(&mut line)?;
            line.trim_end().to_string()
        }
    };
    println!("{answer}");
    Ok(ExitCode::SUCCESS)
}

fn matches(item: &Item, filter: &str) -> bool {
    let texts = [&item.name, &item.group].into_iter().chain(&item.tags).chain(&item.public_ip).chain(&item.site);
    texts.into_iter().any(|t| t.to_lowercase().contains(filter))
}

fn print_table(items: &[Item]) {
    let width = |f: fn(&Item) -> &str| items.iter().map(|i| f(i).chars().count()).max().unwrap_or(0).min(48);
    let (name, group) = (width(|i| &i.name), width(|i| &i.group));
    for i in items {
        let mark = if i.blocked.is_some() { "-" } else { " " };
        let state = i.state.as_ref().map(|s| format!("  [{}]", s.text)).unwrap_or_default();
        println!("{}", visible(&format!("{mark} {:name$}  {:group$}  {}{state}", i.name, i.group, i.summary())));
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    #[test]
    fn the_commands_are_consistent() {
        super::Cli::command().debug_assert();
    }
}
