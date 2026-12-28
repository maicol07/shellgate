use std::{
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
};

use crate::{
    catalog::{Catalog, ResolveError},
    paths::PathsError,
};

/// The Windows build: only this one can talk to agents on a named pipe.
const SYSTEM_SSH: &str = r"System32\OpenSSH\ssh.exe";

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
    Command::new(&program).args(argv).status().map_err(|source| TerminalError::Start { program, source })
}

/// Opens a connection in a new Windows Terminal tab.
///
/// The tab runs `shellgate exec <id>`: the real command never goes through
/// Windows Terminal or PowerShell, which would alter its quoting. The tab does
/// not inherit this environment, so the vault is passed as an argument.
pub fn open_in_terminal(vault_dir: &Path, name: &str, id: &str) -> Result<(), TerminalError> {
    let start = |program: &str, source| TerminalError::Start { program: program.into(), source };
    let cli = std::env::current_exe().map_err(|e| start("shellgate", e))?.with_file_name("shellgate.exe");
    if !cli.is_file() {
        return Err(start(&cli.to_string_lossy(), std::io::ErrorKind::NotFound.into()));
    }
    Command::new("wt.exe")
        .args(["-w", "0", "new-tab", "--title", &escape(name)])
        .arg(escape(&cli.to_string_lossy()))
        .args(["--vault", &escape(&vault_dir.to_string_lossy()), "exec", &escape(id)])
        .spawn()
        .map_err(|e| start("wt.exe", e))?;
    Ok(())
}

/// Windows Terminal splits its arguments at every semicolon.
fn escape(argument: &str) -> String {
    argument.replace(';', r"\;")
}

fn system_ssh() -> Option<String> {
    let path = PathBuf::from(std::env::var_os("SystemRoot")?).join(SYSTEM_SSH);
    path.is_file().then(|| path.to_string_lossy().into_owned())
}
