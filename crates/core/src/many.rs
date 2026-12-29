//! The same command on several systems.

use std::{
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::Duration,
};

use crate::{
    catalog::{Catalog, ResolveError},
    process,
    script::Script,
    terminal::{self, TerminalError},
};

const TIMEOUT: Duration = Duration::from_secs(120);
/// More logins at once could look like an attack, or ask for too many approvals.
const TOGETHER: usize = 8;
/// What is worth showing of each output.
const LONGEST: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum AskError {
    #[error(transparent)]
    Resolve(#[from] ResolveError),
    #[error(transparent)]
    Terminal(#[from] TerminalError),
    #[error("cannot start the command: {0}")]
    Start(#[from] std::io::Error),
    #[error("no answer in time: the command may still be running there")]
    Timeout,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// `None` when a signal ended the command.
    pub code: Option<i32>,
    /// The output, then the errors.
    pub text: String,
}

/// Runs a line of `sh`, or of PowerShell on this PC, on each connection. `done` gets the position of the connection.
pub fn ask_all(catalog: &Catalog, ids: &[String], line: &str, done: impl Fn(usize, Result<Reply, AskError>) + Sync) {
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..TOGETHER.min(ids.len()) {
            scope.spawn(|| {
                while let Some((index, id)) = {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    ids.get(index).map(|id| (index, id))
                } {
                    done(index, ask(catalog, id, line));
                }
            });
        }
    });
}

/// Like [`ask_all`], on one connection.
pub fn ask(catalog: &Catalog, id: &str, line: &str) -> Result<Reply, AskError> {
    let route = catalog.route(id)?;
    let mut line = line.to_string();
    if route.hops.is_empty() {
        // Otherwise PowerShell answers in the old character set of the console.
        line.insert_str(0, "[Console]::OutputEncoding = [Text.Encoding]::UTF8; ");
    }
    let command = Script::line(&line).command(&route)?;
    let output = process::run(&mut terminal::background(catalog, &route, &command)?, TIMEOUT)?;
    let status = output.status.ok_or(AskError::Timeout)?;
    let mut text = shorten(String::from_utf8_lossy(&output.stdout).into_owned());
    let errors = shorten(output.stderr);
    if !text.is_empty() && !text.ends_with('\n') && !errors.is_empty() {
        text.push('\n');
    }
    Ok(Reply { code: status.code(), text: (text + &errors).replace("\r\n", "\n") })
}

fn shorten(mut text: String) -> String {
    if text.len() > LONGEST {
        let end = (0..=LONGEST).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
        text.truncate(end);
        text.push_str("\n[…]\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_between_characters() {
        let text = shorten("è".repeat(LONGEST));
        assert!(text.len() < LONGEST + 10 && text.ends_with("[…]\n"));
        assert_eq!(shorten("a".into()), "a");
    }
}
