//! The `shellgate` command in every terminal, on macOS. On Windows the installer does it.

use std::{fs, io, path::Path, process::Command, time::Duration};

use crate::{
    process::{self, Output},
    quote::quote,
    terminal::{TerminalError, cli},
};

/// In the default `PATH` of macOS, but only an administrator can write there.
const LINK: &str = "/usr/local/bin/shellgate";
/// How long the user has to answer the request of macOS.
const ANSWER: Duration = Duration::from_secs(300);
/// What `osascript` writes when the user refuses.
const CANCELLED: &str = "(-128)";

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error(transparent)]
    Program(#[from] TerminalError),
    #[error("move Shellgate to Applications, then open it from there")]
    Temporary,
    #[error("{LINK} is already there, and it is not a link")]
    Taken,
    #[error("cannot create {LINK}: {0}")]
    Failed(String),
    #[error("{LINK} was created, but your user cannot open it: check the permissions of its folder")]
    Unreachable,
}

/// Links the command line program in the `PATH`, after macOS has asked for an administrator.
/// `false` when the user has refused, or has not answered.
pub fn install_command() -> Result<bool, InstallError> {
    let cli = cli()?;
    if is_temporary(&cli) {
        return Err(InstallError::Temporary);
    }
    if fs::symlink_metadata(LINK).is_ok_and(|m| !m.is_symlink()) {
        return Err(InstallError::Taken);
    }
    let mut command = Command::new("/usr/bin/osascript");
    // The script is an argument, so that AppleScript needs no quoting of its own.
    command.args(["-e", "on run argv", "-e", "do shell script (item 1 of argv) with administrator privileges"]);
    command.args(["-e", "end run", &script(&cli, Path::new(LINK))]);
    let output = process::run(&mut command, ANSWER).map_err(|e: io::Error| InstallError::Failed(e.to_string()))?;
    if !is_done(&output)? {
        return Ok(false);
    }
    let is_ours = fs::canonicalize(LINK).ok().is_some_and(|found| fs::canonicalize(&cli).is_ok_and(|c| c == found));
    if is_ours { Ok(true) } else { Err(InstallError::Unreachable) }
}

fn is_done(output: &Output) -> Result<bool, InstallError> {
    if output.success() {
        Ok(true)
    } else if output.status.is_none() || output.stderr.contains(CANCELLED) {
        Ok(false)
    } else {
        Err(InstallError::Failed(output.stderr.trim().to_owned()))
    }
}

/// In the disk image, or where macOS runs an app that was not moved from where it was downloaded: the link would break.
fn is_temporary(cli: &Path) -> bool {
    cli.starts_with("/Volumes") || cli.components().any(|c| c.as_os_str() == "AppTranslocation")
}

/// Replaces a link, for example to where the app was before, but never a file.
fn script(cli: &Path, link: &Path) -> String {
    let folder = quote(&link.parent().expect("the link is in a folder").to_string_lossy());
    let (cli, link) = (quote(&cli.to_string_lossy()), quote(&link.to_string_lossy()));
    format!("set -e; umask 022; mkdir -p {folder}; if [ -L {link} ]; then rm {link}; fi; ln -s {cli} {link}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_a_link_but_not_a_file() {
        let folder = std::env::temp_dir().join(format!("shellgate-install-{}", std::process::id()));
        let link = folder.join("it's new/shellgate");
        let run = |cli: &str| {
            let script = script(Path::new(cli), &link);
            Command::new("/bin/sh").args(["-c", &script]).output().unwrap().status.success()
        };
        assert!(run("/old app/shellgate"));
        assert!(run("/new app/shellgate"));
        assert_eq!(fs::read_link(&link).unwrap(), Path::new("/new app/shellgate"));
        fs::remove_file(&link).unwrap();
        fs::write(&link, "mine").unwrap();
        assert!(!run("/new app/shellgate"));
        assert_eq!(fs::read_to_string(&link).unwrap(), "mine");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn refuses_places_that_do_not_last() {
        assert!(is_temporary(Path::new("/Volumes/Shellgate/Shellgate.app/Contents/MacOS/shellgate")));
        assert!(is_temporary(Path::new("/private/var/folders/x/T/AppTranslocation/1/d/Shellgate.app/shellgate")));
        assert!(!is_temporary(Path::new("/Applications/Shellgate.app/Contents/MacOS/shellgate")));
    }
}
