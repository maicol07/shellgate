use std::{
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
};

use crate::{
    askpass, bridge,
    catalog::{Catalog, Item, ResolveError},
    hop::{Hop, Route},
    paths::PathsError,
    script::{Entrance, Script},
    workspace::Workspace,
};

/// The packages of Windows Terminal: stable, preview and canary.
const PACKAGES: [&str; 3] = [
    "Microsoft.WindowsTerminal_8wekyb3d8bbwe",
    "Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe",
    "Microsoft.WindowsTerminalCanary_8wekyb3d8bbwe",
];
/// The Windows build: only this one can talk to agents on a named pipe.
const SYSTEM_SSH: &str = r"System32\OpenSSH\ssh.exe";
/// Color of the tabs of production systems.
const PRODUCTION_TAB: &str = "#C42B1C";
/// Never wait forever: neither to connect, nor for a system that disappeared.
const LIMITS: [&str; 4] = ["-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=15"];

/// The Windows Terminal window used last, or a new one.
pub const LAST_WINDOW: &str = "0";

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
pub fn launch(
    catalog: &mut Catalog,
    id: &str,
    entrance: &Entrance,
    command: &[String],
    tty: bool,
) -> Result<ExitStatus, TerminalError> {
    let route = entrance.apply(catalog.route(id)?)?;
    let argv = if command.is_empty() { route.shell_command() } else { route.run_command(command, tty) };
    if command.is_empty() {
        catalog.mark_used(id)?;
    }
    run_here(catalog, &route, argv)
}

/// Runs a command that a route already wraps, in the current terminal.
pub fn run_here(catalog: &Catalog, route: &Route, argv: Vec<String>) -> Result<ExitStatus, TerminalError> {
    let mut child = local(catalog, argv)?;
    if starts_with_ssh(route) {
        askpass::prepare(&mut child, catalog, route, &cli()?, true);
    }
    let program = child.get_program().to_string_lossy().into_owned();
    child.status().map_err(|source| TerminalError::Start { program, source })
}

/// A command at the end of a route, for when nobody can answer questions.
pub fn background(catalog: &Catalog, route: &Route, command: &[String]) -> Result<Command, TerminalError> {
    background_argv(catalog, route, route.run_command(command, false))
}

/// Like [`background`], for a command that the route already wraps.
pub fn background_argv(catalog: &Catalog, route: &Route, mut argv: Vec<String>) -> Result<Command, TerminalError> {
    if !starts_with_ssh(route) {
        return local(catalog, argv);
    }
    argv.splice(1..1, LIMITS.map(String::from));
    let mut command = local(catalog, argv.clone())?;
    if cli().is_ok_and(|cli| askpass::prepare(&mut command, catalog, route, &cli, false)) {
        return Ok(command);
    }
    argv.splice(1..1, ["-o".to_string(), "BatchMode=yes".to_string()]);
    local(catalog, argv)
}

fn starts_with_ssh(route: &Route) -> bool {
    matches!(route.hops.first(), Some(Hop::Ssh { .. }))
}

fn local(catalog: &Catalog, argv: Vec<String>) -> Result<Command, TerminalError> {
    let (program, arguments) = argv.split_first().expect("a route always gives a program");
    if program != "ssh" {
        let mut command = Command::new(program);
        command.args(arguments);
        // As another user, the socket would not be readable.
        if let ("wsl.exe", [_, distribution, option, ..]) = (program.as_str(), arguments)
            && option != "-u"
        {
            bridge::prepare(&mut command, distribution);
        }
        return Ok(command);
    }
    let mut command = Command::new(system_ssh().unwrap_or_else(|| program.clone()));
    command.arg("-F").arg(catalog.write_ssh_config()?).args(arguments);
    Ok(command)
}

/// Opens a connection in a new Windows Terminal tab, in the window with that name. If there is none, it is created.
///
/// The tab runs `shellgate exec <id>`: the real command never goes through
/// Windows Terminal or PowerShell, which would alter its quoting. The tab does
/// not inherit this environment, so the workspace is passed as an argument.
pub fn open_in_terminal(
    window: &str,
    workspace: &Workspace,
    item: &Item,
    entrance: &Entrance,
) -> Result<(), TerminalError> {
    new_tab(window, workspace, item, &[&["exec", &item.id], &entrance.arguments()[..]].concat())
}

/// Runs a script on a connection in a new tab, which stays open at the end. The user has already seen the text, and
/// the tab refuses to run another one.
pub fn run_in_terminal(window: &str, workspace: &Workspace, item: &Item, script: &Script) -> Result<(), TerminalError> {
    new_tab(window, workspace, item, &["run", &script.id, &item.id, "--approved", &script.digest(), "--wait"])
}

/// Clones the repository of a connection in a new tab, in `folder` if there is one.
pub fn clone_in_terminal(
    window: &str,
    workspace: &Workspace,
    item: &Item,
    folder: Option<&Path>,
) -> Result<(), TerminalError> {
    let folder = folder.map(|f| f.to_string_lossy().into_owned());
    let mut arguments = vec!["clone", &item.id];
    arguments.extend(folder.iter().flat_map(|f| ["--into", f]));
    new_tab(window, workspace, item, &arguments)
}

fn new_tab(window: &str, workspace: &Workspace, item: &Item, arguments: &[&str]) -> Result<(), TerminalError> {
    let mut command = Command::new("wt.exe");
    command.args(["-w", window, "new-tab", "--title", &escape(&item.name)]);
    if item.production {
        command.args(["--tabColor", PRODUCTION_TAB]);
    }
    command
        .arg(escape(&cli()?.to_string_lossy()))
        .args(workspace.args().iter().map(|a| escape(a)))
        .args(arguments.iter().map(|a| escape(a)))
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

/// The settings file of Windows Terminal, if it opens new instances as tabs of a window that is already there.
///
/// It never looks at the names of the windows, so they may end up in the one of the app.
pub fn shared_window_settings() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    // The data of a package may stay after it is removed, its `wt.exe` does not.
    let installed = PACKAGES.iter().filter(|p| base.join(r"Microsoft\WindowsApps").join(p).is_dir());
    installed.map(|p| base.join("Packages").join(p).join(r"LocalState\settings.json")).find(|file| {
        // Without a file, or with one that it cannot read, Windows Terminal uses its defaults.
        std::fs::read_to_string(file).is_ok_and(|text| reuses_windows(&text))
    })
}

fn reuses_windows(settings: &str) -> bool {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Chosen {
        windowing_behavior: Option<String>,
    }
    let chosen = json5::from_str::<Chosen>(settings.trim_start_matches('\u{feff}'));
    let behavior = chosen.ok().and_then(|c| c.windowing_behavior);
    matches!(behavior.as_deref(), Some("useExisting" | "useAnyExisting"))
}

/// Windows Terminal splits its arguments at every semicolon.
fn escape(argument: &str) -> String {
    argument.replace(';', r"\;")
}

pub fn system_ssh() -> Option<String> {
    let path = PathBuf::from(std::env::var_os("SystemRoot")?).join(SYSTEM_SSH);
    path.is_file().then(|| path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_when_new_terminals_share_a_window() {
        let reused =
            "\u{feff}{ // mine\n \"windowingBehavior\": \"useAnyExisting\", /* x */ \"profiles\": {\"list\": [],}, }";
        assert!(reuses_windows(reused));
        assert!(reuses_windows(r#"{"windowingBehavior": "useExisting"}"#));
        assert!(!reuses_windows(r#"{"windowingBehavior": "useNew"}"#));
        assert!(!reuses_windows(r#"{ /* "windowingBehavior": "useExisting" */ }"#));
        assert!(!reuses_windows("{"));
    }
}
