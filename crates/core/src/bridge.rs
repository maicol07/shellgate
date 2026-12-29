//! The SSH agent of Windows inside WSL: `systemd` listens on a socket there, and starts `shellgate agent-relay` for
//! each program that asks.

use std::{
    io::{self, Read, Write},
    process::Command,
    time::Duration,
};

use crate::{
    process, ssh_config,
    terminal::{self, TerminalError},
    workspace::{Settings, WorkspaceError},
};

const SETUP: &str = include_str!("bridge.sh");
const TIMEOUT: Duration = Duration::from_secs(60);
const USUAL_AGENT: &str = r"\\.\pipe\openssh-ssh-agent";
/// The largest message of OpenSSH.
const LONGEST: u32 = 256 * 1024;
/// The first line of `bridge.sh` that is for us, after what the profile of the user may print.
const ANSWER: &str = "shellgate-socket=";

#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    #[error("{0} is not a WSL distribution of this PC")]
    Unknown(String),
    #[error("{0} does not use systemd, which has to listen for the agent")]
    NoSystemd(String),
    #[error("no answer in time")]
    Timeout,
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Terminal(#[from] TerminalError),
    #[error(transparent)]
    Settings(#[from] WorkspaceError),
    #[error("cannot reach the SSH agent: {0}")]
    Io(#[from] io::Error),
}

/// Makes the agent of this PC available in a distribution, and gives its socket there.
pub fn bridge_agent(distribution: &str) -> Result<String, BridgeError> {
    let program = terminal::cli()?.to_string_lossy().replace('\\', "/");
    let socket = setup(distribution, &["enable", &program])?.ok_or(BridgeError::Timeout)?;
    let mut settings = Settings::load()?;
    settings.bridges.insert(distribution.into(), socket.clone());
    settings.save()?;
    Ok(socket)
}

pub fn unbridge_agent(distribution: &str) -> Result<(), BridgeError> {
    let mut settings = Settings::load()?;
    // The distribution may no longer exist.
    if crate::distributions().iter().any(|d| d == distribution) {
        setup(distribution, &["disable"])?;
    }
    settings.bridges.remove(distribution);
    Ok(settings.save()?)
}

fn setup(distribution: &str, arguments: &[&str]) -> Result<Option<String>, BridgeError> {
    if !crate::distributions().iter().any(|d| d == distribution) {
        return Err(BridgeError::Unknown(distribution.into()));
    }
    let mut command = Command::new("wsl.exe");

    command.args(["-d", distribution, "--exec", "/bin/sh", "-lc", &SETUP.replace("\r\n", "\n"), "sh"]);
    let output = process::run(command.args(arguments).env("WSL_UTF8", "1"), TIMEOUT)?;
    match output.status.map(|s| s.code()) {
        None => Err(BridgeError::Timeout),
        Some(Some(0)) => {
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            Ok(text.lines().find_map(|l| l.strip_prefix(ANSWER)).map(|s| s.trim().to_string()))
        }
        Some(Some(3)) => Err(BridgeError::NoSystemd(distribution.into())),
        Some(_) => Err(BridgeError::Failed(output.stderr.trim().into())),
    }
}

/// Tells a program that starts in a distribution where the agent is.
pub fn prepare(command: &mut Command, distribution: &str) {
    let Some(socket) = Settings::load().ok().and_then(|mut s| s.bridges.remove(distribution)) else { return };
    let shared = std::env::var("WSLENV").ok().filter(|v| !v.is_empty()).map(|v| v + ":").unwrap_or_default();
    command.env("SSH_AUTH_SOCK", socket).env("WSLENV", format!("{shared}SSH_AUTH_SOCK/u"));
}

/// Connects a program in WSL, through the standard input and output, with the agent of the active workspace.
pub fn relay_agent() -> Result<(), BridgeError> {
    let settings = Settings::load()?;
    let workspace = settings.workspaces.iter().find(|w| w.name == settings.active);
    let agent = workspace.and_then(|w| w.agent.as_deref()).filter(|a| ssh_config::is_pipe(a)).unwrap_or(USUAL_AGENT);
    Ok(relay(io::stdin().lock(), io::stdout().lock(), connect(agent)?)?)
}

#[cfg(windows)]
fn connect(pipe: &str) -> io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const SECURITY_IDENTIFICATION: u32 = 0x1_0000;
    const ERROR_PIPE_BUSY: i32 = 231;
    let mut tries = 0;
    loop {
        // Whoever has the pipe can know who the user is, not act in their place.
        let file =
            std::fs::OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(pipe);
        match file {
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY) && tries < 50 => tries += 1,
            other => return other,
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(not(windows))]
fn connect(pipe: &str) -> io::Result<std::fs::File> {
    std::fs::File::open(pipe)
}

/// The agent only answers, so one message at a time is enough: Windows cannot read and write a pipe together.
fn relay(mut input: impl Read, mut output: impl Write, mut agent: impl Read + Write) -> io::Result<()> {
    while let Some(request) = message(&mut input)? {
        agent.write_all(&request)?;
        let Some(answer) = message(&mut agent)? else { break };
        output.write_all(&answer)?;
        output.flush()?;
    }
    Ok(())
}

/// The next message with its length in front, or `None` at the end.
fn message(from: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0; 4];
    match from.read_exact(&mut length) {
        Err(error) if matches!(error.kind(), io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe) => {
            return Ok(None);
        }
        result => result?,
    }
    let size = u32::from_be_bytes(length);
    if size > LONGEST {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "a message is too long"));
    }
    let mut message = length.to_vec();
    message.resize(4 + size as usize, 0);
    from.read_exact(&mut message[4..])?;
    Ok(Some(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Agent(io::Cursor<Vec<u8>>, Vec<u8>);

    impl Read for Agent {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl Write for Agent {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.1.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn relays_whole_messages() {
        let mut agent = Agent(io::Cursor::new(b"\0\0\0\x02ok\0\0\0\x01!".to_vec()), Vec::new());
        let mut out = Vec::new();
        relay(&b"\0\0\0\x01a\0\0\0\x03bcd"[..], &mut out, &mut agent).unwrap();
        assert_eq!(
            (agent.1.as_slice(), out.as_slice()),
            (&b"\0\0\0\x01a\0\0\0\x03bcd"[..], &b"\0\0\0\x02ok\0\0\0\x01!"[..])
        );
        assert!(message(&mut &b"\xff\xff\xff\xff"[..]).is_err() && message(&mut &b"\0\0\0\x05a"[..]).is_err());
    }
}
