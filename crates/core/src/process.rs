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

/// Starts the command without a console window.
pub fn hide(command: &mut Command) {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, CREATE_NO_WINDOW);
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

#[cfg(not(windows))]
pub fn stop_tree(_: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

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
