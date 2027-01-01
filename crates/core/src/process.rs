//! Child processes that must not hang the caller.

use std::{
    io::{self, Read},
    process::{Command, ExitStatus, Stdio},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const POLL: Duration = Duration::from_millis(15);
/// How long to wait for the last output once the process has ended.
const DRAIN: Duration = Duration::from_secs(1);

pub struct Output {
    /// `None` when the time ran out and the process was stopped.
    pub status: Option<ExitStatus>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Output {
    pub fn success(&self) -> bool {
        self.status.is_some_and(|s| s.success())
    }
}

/// Runs a command without a window, and stops it with its children after `timeout`.
pub fn run(command: &mut Command, timeout: Duration) -> io::Result<Output> {
    run_until(command, timeout, || false)
}

/// Like [`run`], but also stops when `is_cancelled` says so.
pub fn run_until(command: &mut Command, timeout: Duration, is_cancelled: impl Fn() -> bool) -> io::Result<Output> {
    hide(command);
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let stdout = collect(child.stdout.take().expect("stdout is piped"));
    let stderr = collect(child.stderr.take().expect("stderr is piped"));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if start.elapsed() > timeout || is_cancelled() {
            stop_tree(child.id());
            let _ = child.kill();
            child.wait()?;
            break None;
        }
        thread::sleep(POLL);
    };
    Ok(Output { status, stdout: finish(&stdout), stderr: String::from_utf8_lossy(&finish(&stderr)).into_owned() })
}

/// Takes the `PATH` of the user: Finder starts programs with the one of the system, which lacks Homebrew and the like.
/// To call before anything else runs. In a terminal it is already right.
#[cfg(target_os = "macos")]
pub fn adopt_path() {
    if std::env::var_os("TERM").is_some() {
        return;
    }
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into());
    let mut command = Command::new(shell);
    // shortcut: only what a login shell sets, not `.zshrc`, which can be slow or ask something; add `-i` if missed.
    command.args(["-l", "-c", "/usr/bin/printenv PATH"]);
    let Ok(output) = run(&mut command, Duration::from_secs(3)) else { return };
    // The shell may greet before it.
    if let Some(path) = String::from_utf8_lossy(&output.stdout).lines().last().filter(|_| output.success()) {
        // SAFETY: nothing else is running yet.
        unsafe { std::env::set_var("PATH", path) };
    }
}

/// Starts the command without a console window or, outside Windows, in a group of its own for [`stop_tree`].
pub fn hide(command: &mut Command) {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, CREATE_NO_WINDOW);
    #[cfg(not(windows))]
    std::os::unix::process::CommandExt::process_group(command, 0);
}

pub type Reader = (JoinHandle<()>, Arc<Mutex<Vec<u8>>>);

/// Reads a pipe in the background.
pub fn collect(mut pipe: impl Read + Send + 'static) -> Reader {
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let target = buffer.clone();
    let reader = thread::spawn(move || {
        let mut chunk = [0; 8192];
        while let Ok(n @ 1..) = pipe.read(&mut chunk) {
            target.lock().expect("no reader panics").extend_from_slice(&chunk[..n]);
        }
    });
    (reader, buffer)
}

/// A grandchild can keep the pipe open for good, so the wait is limited.
pub fn finish((reader, buffer): &Reader) -> Vec<u8> {
    let start = Instant::now();
    while !reader.is_finished() && start.elapsed() < DRAIN {
        thread::sleep(POLL);
    }
    std::mem::take(&mut buffer.lock().expect("no reader panics"))
}

/// `ssh` starts another `ssh` for each jump host, and `git` starts `ssh`.
#[cfg(windows)]
pub fn stop_tree(id: u32) {
    use std::os::windows::process::CommandExt;
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &id.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// The command must come from [`hide`]: its id is the one of its group too.
#[cfg(not(windows))]
pub fn stop_tree(id: u32) {
    let group = format!("-{id}");
    let _ =
        Command::new("/bin/kill").args(["-KILL", "--", &group]).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// The same command, which ends with its children when this program does, even if it is killed: the kernel then closes
/// the pipe that `sh` reads. The caller must leave the input piped and keep the child.
#[cfg(not(windows))]
pub fn supervised(command: &Command) -> Command {
    const SUPERVISOR: &str = "exec 3<&0; \"$@\" </dev/null 3<&- & child=$!
(read -r _ <&3; kill -KILL 0) >/dev/null 2>&1 & wait $child; kill -KILL 0";
    let mut out = Command::new("/bin/sh");
    out.args(["-c", SUPERVISOR, "shellgate"]).arg(command.get_program()).args(command.get_args());
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => out.env(name, value),
            None => out.env_remove(name),
        };
    }
    hide(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    fn is_running(mark: &str) -> bool {
        Command::new("/usr/bin/pgrep").args(["-f", mark]).stdout(Stdio::null()).status().unwrap().success()
    }

    #[cfg(not(windows))]
    #[test]
    fn stops_a_stuck_tree() {
        let start = Instant::now();
        let mut stuck = Command::new("sh");
        stuck.args(["-c", "echo before; sleep 31.4151 & sleep 31.4151; :"]);
        let output = run(&mut stuck, Duration::from_millis(700)).unwrap();
        assert!(output.status.is_none() && start.elapsed() < Duration::from_secs(5));
        assert!(output.stdout.starts_with(b"before") && !is_running("sleep 31.4151"));
        assert!(run(Command::new("sh").args(["-c", "exit 0"]), DRAIN).unwrap().success());
    }

    #[cfg(not(windows))]
    #[test]
    fn a_supervised_command_ends_with_its_parent() {
        let start = |line: &str| {
            let mut command = supervised(Command::new("sh").args(["-c", line]).env("SG_TEST", "it's"));
            command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap()
        };
        let mut child = start("sleep 31.4152 & sleep 31.4152; :");
        thread::sleep(Duration::from_millis(300));
        assert!(is_running("sleep 31.4152") && child.try_wait().unwrap().is_none());
        // What the kernel does when this program is killed.
        drop(child.stdin.take());
        child.wait().unwrap();
        thread::sleep(Duration::from_millis(300));
        assert!(!is_running("sleep 31.4152"));
        // Its own end is noticed too, with all the output.
        let mut child = start("echo \"$SG_TEST\"; exit 3");
        let mut text = String::new();
        child.stdout.take().unwrap().read_to_string(&mut text).unwrap();
        assert!(text == "it's\n" && !child.wait().unwrap().success());
    }

    #[cfg(windows)]
    #[test]
    fn stops_a_stuck_tree() {
        let start = Instant::now();
        let mut stuck = Command::new("cmd");
        stuck.args(["/c", "echo before& %SystemRoot%\\System32\\ping -n 30 127.0.0.1"]);
        let output = run(&mut stuck, Duration::from_millis(700)).unwrap();
        assert!(output.status.is_none() && start.elapsed() < Duration::from_secs(5));
        assert!(String::from_utf8_lossy(&output.stdout).starts_with("before"));
        let mut stuck = Command::new("cmd");
        stuck.args(["/c", "%SystemRoot%\\System32\\ping -n 30 127.0.0.1"]);
        let start = Instant::now();
        let output = run_until(&mut stuck, Duration::from_secs(20), || start.elapsed() > DRAIN).unwrap();
        assert!(output.status.is_none() && start.elapsed() < Duration::from_secs(5), "cancelled");
        assert!(run(Command::new("cmd").args(["/c", "exit 0"]), DRAIN).unwrap().success());
    }
}
