use std::{
    error::Error,
    io::{BufRead, BufReader, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
};

use clap::{Parser, Subcommand};
use shellgate_core::{
    ASKPASS_VARIABLE, Action as Operation, Answer, Catalog, Conflict, Item, KEYRING, Log, Named, Outcome, Settings,
    Side, Stale, Why, Workspace, askpass, check, clone, forget_password, launch, open_in_terminal, refresh, steps,
    store_password, sync,
};

/// Opens shells on remote and nested systems.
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
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// List connections
    Ls {
        /// Show only connections whose name, group or tags contain this text
        filter: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Open a connection in a new Windows Terminal tab
    Open {
        /// Name, part of the name, or id
        connection: String,
    },
    /// Open a connection here, or run a command in it
    Exec {
        /// Name, part of the name, or id
        connection: String,
        /// Command to run instead of a shell
        #[arg(last = true)]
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
    /// Write the vault's SSH hosts to a file that ~/.ssh/config can include
    SshConfig,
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
    /// Make a workspace the active one
    Use { name: String },
}

fn main() -> ExitCode {
    let result = match (std::env::var(ASKPASS_VARIABLE), std::env::args().nth(1)) {
        (Ok(request), Some(prompt)) => answer_ssh(&request, &prompt),
        _ => run(Cli::parse()),
    };
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("shellgate: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode, Box<dyn Error>> {
    if let Action::Workspace { action } = cli.command {
        return workspaces(action).map(|()| ExitCode::SUCCESS);
    }
    let workspace = Workspace::choose(cli.vault, cli.workspace.as_deref())?;
    if let Action::Sync { prefer } = cli.command {
        return sync_all(&workspace, prefer);
    }
    let mut catalog = Catalog::load(&workspace)?;
    match cli.command {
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
        Action::Open { connection } => {
            let item = catalog.find(&connection)?;
            catalog.route(&item.id)?;
            open_in_terminal(&workspace, &item)?;
        }
        Action::Exec { connection, command } => {
            let item = catalog.find(&connection)?;
            let tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
            let status = launch(&mut catalog, &item.id, &command, tty)?;
            return Ok(ExitCode::from(status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1)));
        }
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
        Action::Cleanup => {
            catalog.listen()?;
            for Stale { item, why } in catalog.stale() {
                let why = match why {
                    Why::Gone => "no longer exists".into(),
                    Why::Duplicate(name) => format!("same as {name}"),
                    Why::Silent(_) => "silent for a long time".into(),
                };
                println!("{}  {} ({}): {why}", item.id, item.name, item.group);
            }
        }
        Action::Password { identity, op, clear } => set_password(&catalog, &identity, op, clear)?,
        Action::Workspace { .. } | Action::Sync { .. } => unreachable!("handled before the vault is read"),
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

fn refresh_all(catalog: &Catalog, filter: &str) -> Result<ExitCode, Box<dyn Error>> {
    let mut sources = catalog.sources();
    sources.retain(|(id, _)| catalog.name(id).to_lowercase().contains(filter));
    let results: Vec<_> = std::thread::scope(|scope| {
        let work: Vec<_> = sources.iter().map(|(id, _)| (id, scope.spawn(|| refresh(catalog, id)))).collect();
        work.into_iter().map(|(id, work)| (id, work.join().expect("a refresh does not panic"))).collect()
    });
    let mut code = ExitCode::SUCCESS;
    for (id, result) in results {
        match result {
            Ok(()) => println!("{}: ok", catalog.name(id)),
            Err(error) => {
                code = ExitCode::FAILURE;
                println!("{}: {error}", catalog.name(id));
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

fn check_steps(catalog: &Catalog, item: &Item) -> Result<ExitCode, Box<dyn Error>> {
    for step in steps(catalog, &item.id)? {
        print!("{} ... ", step.name);
        std::io::stdout().flush()?;
        if let Err(failure) = check(catalog, &item.id, &step) {
            println!("{failure}");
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
    }
    Ok(settings.save()?)
}

fn set_password(catalog: &Catalog, name: &str, op: Option<String>, clear: bool) -> Result<(), Box<dyn Error>> {
    let mut named: Vec<Named> = catalog.identities();
    named.extend(catalog.gateways());
    let lower = name.to_lowercase();
    let found: Vec<&Named> = named.iter().filter(|n| n.id == name || n.name.to_lowercase() == lower).collect();
    let [identity] = found[..] else {
        return Err(format!("{} identities are called \"{name}\"", found.len()).into());
    };
    let mut settings = Settings::load()?;
    let workspace = settings.workspaces.iter_mut().find(|w| w.name == catalog.workspace().name);
    let workspace = workspace.ok_or("passwords need a workspace, not a vault given with --vault")?;
    if clear {
        workspace.passwords.remove(&identity.id);
        workspace.password_targets.remove(&identity.id);
        forget_password(&identity.id)?;
    } else if let Some(reference) = op {
        if !reference.starts_with("op://") {
            return Err("the reference must start with op://".into());
        }
        workspace.passwords.insert(identity.id.clone(), reference);
    } else {
        store_password(&identity.id, &rpassword::prompt_password(format!("Password for {}: ", identity.name))?)?;
        workspace.passwords.insert(identity.id.clone(), KEYRING.into());
    }
    if !clear {
        let targets = catalog.password_targets(&identity.id);
        println!("Only these systems will receive it. For new ones, run this command again:");
        targets.iter().for_each(|t| println!("  {t}"));
        workspace.password_targets.insert(identity.id.clone(), targets);
    }
    Ok(settings.save()?)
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
            write!(std::fs::OpenOptions::new().write(true).open("CONOUT$")?, "{prompt}")?;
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
    [&item.name, &item.group].into_iter().chain(&item.tags).any(|t| t.to_lowercase().contains(filter))
}

fn print_table(items: &[Item]) {
    let width = |f: fn(&Item) -> &str| items.iter().map(|i| f(i).chars().count()).max().unwrap_or(0).min(48);
    let (name, group) = (width(|i| &i.name), width(|i| &i.group));
    for i in items {
        let mark = if i.blocked.is_some() { "-" } else { " " };
        let state = i.state.as_ref().map(|s| format!("  [{}]", s.text)).unwrap_or_default();
        println!("{mark} {:name$}  {:group$}  {}{state}", i.name, i.group, i.detail);
    }
}
