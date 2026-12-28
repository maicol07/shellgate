use std::{error::Error, io::IsTerminal, path::PathBuf, process::ExitCode};

use clap::{Parser, Subcommand};
use shellgate_core::{Catalog, Item, launch, open_in_terminal, vault_dir};

/// Opens shells on remote and nested systems.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// XPipe vault to read instead of SHELLGATE_VAULT or the local one
    #[arg(long)]
    vault: Option<PathBuf>,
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
    /// Write the vault's SSH hosts to a file that ~/.ssh/config can include
    SshConfig,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("shellgate: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode, Box<dyn Error>> {
    let vault = vault_dir(cli.vault)?;
    let mut catalog = Catalog::load(&vault)?;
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
            open_in_terminal(&vault, &item.name, &item.id)?;
        }
        Action::Exec { connection, command } => {
            let item = catalog.find(&connection)?;
            let tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
            let status = launch(&mut catalog, &item.id, &command, tty)?;
            return Ok(ExitCode::from(status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1)));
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

fn matches(item: &Item, filter: &str) -> bool {
    [&item.name, &item.group].into_iter().chain(&item.tags).any(|t| t.to_lowercase().contains(filter))
}

fn print_table(items: &[Item]) {
    let width = |f: fn(&Item) -> &str| items.iter().map(|i| f(i).chars().count()).max().unwrap_or(0).min(48);
    let (name, group) = (width(|i| &i.name), width(|i| &i.group));
    for i in items {
        let mark = if i.blocked.is_some() { "-" } else { " " };
        println!("{mark} {:name$}  {:group$}  {}", i.name, i.group, i.detail);
    }
}
