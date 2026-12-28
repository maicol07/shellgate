use std::{
    path::PathBuf,
    process::{Command, ExitStatus},
};

use crate::{
    askpass,
    catalog::{Catalog, Item, ResolveError},
    hop::Hop,
    paths::PathsError,
    workspace::Workspace,
};

/// The Windows build: only this one can talk to agents on a named pipe.
const SYSTEM_SSH: &str = r"System32\OpenSSH\ssh.exe";
/// Color of the tabs of production systems.
const PRODUCTION_TAB: &str = "#C42B1C";

#[derive(Debug, thiserror::Error)]
pub enum TerminalError {
    #[error(transparent)]
    Resolve(#[from] ResolveError),
    #[error(transparent)]
    Paths(#[from] PathsError),
    #[error("cannot start {program}: {source}")]
    Start { program: String, source: std::io::Error },
}

/// Runs a command, or an interactive shell, in the current terminal.
pub fn launch(catalog: &mut Catalog, id: &str, command: &[String], tty: bool) -> Result<ExitStatus, TerminalError> {
    let route = catalog.route(id)?;
    let mut argv = if command.is_empty() { route.shell_command() } else { route.run_command(command, tty) };
    let mut program = argv.remove(0);
    if program == "ssh" {
        let config = catalog.write_ssh_config()?;
        argv.splice(0..0, ["-F".to_string(), config.to_string_lossy().into_owned()]);
        if let Some(system) = system_ssh() {
            program = system;
        }
    }
    if command.is_empty() {
        catalog.mark_used(id)?;
    }
    let mut child = Command::new(&program);
    child.args(argv);
    if route.hops.first().is_some_and(|h| matches!(h, Hop::Ssh { .. })) {
        askpass::prepare(&mut child, catalog, id, &cli()?, true);
    }
    child.status().map_err(|source| TerminalError::Start { program, source })
}

/// Opens a connection in a new Windows Terminal tab.
///
/// The tab runs `shellgate exec <id>`: the real command never goes through
/// Windows Terminal or PowerShell, which would alter its quoting. The tab does
/// not inherit this environment, so the workspace is passed as an argument.
pub fn open_in_terminal(workspace: &Workspace, item: &Item) -> Result<(), TerminalError> {
    let mut command = Command::new("wt.exe");
    command.args(["-w", "0", "new-tab", "--title", &escape(&item.name)]);
    if item.production {
        command.args(["--tabColor", PRODUCTION_TAB]);
    }
    command
        .arg(escape(&cli()?.to_string_lossy()))
        .args(workspace.args().iter().map(|a| escape(a)))
        .args(["exec", &escape(&item.id)])
        .spawn()
        .map_err(|source| TerminalError::Start { program: "wt.exe".into(), source })?;
    Ok(())
}

/// The command line program, next to this one.
pub fn cli() -> Result<PathBuf, TerminalError> {
    let error = |program: &str, source| TerminalError::Start { program: program.into(), source };
    let cli = std::env::current_exe().map_err(|e| error("shellgate", e))?.with_file_name("shellgate.exe");
    if cli.is_file() { Ok(cli) } else { Err(error(&cli.to_string_lossy(), std::io::ErrorKind::NotFound.into())) }
}

/// Windows Terminal splits its arguments at every semicolon.
fn escape(argument: &str) -> String {
    argument.replace(';', r"\;")
}

pub fn system_ssh() -> Option<String> {
    let path = PathBuf::from(std::env::var_os("SystemRoot")?).join(SYSTEM_SSH);
    path.is_file().then(|| path.to_string_lossy().into_owned())
}
