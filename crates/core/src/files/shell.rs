//! Files behind a POSIX shell.

use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, channel},
    },
    thread,
    time::{Duration, Instant},
};

use uuid::Uuid;

use super::{Expected, FileEntry, FileKind, FilesError, Start};
use crate::{
    catalog::Catalog,
    hop::{Hop, Route},
    live::{LiveError, reason},
    process,
    quote::quote,
    terminal,
};

/// Connecting may need an approval of the SSH agent.
const TIMEOUT: Duration = Duration::from_secs(90);
/// How a script says that the target exists, and that it has changed.
const EXISTS: i32 = 17;
const CHANGED: i32 = 18;

pub struct Shell {
    catalog: Arc<Catalog>,
    route: Route,
    /// One connection for all the short commands: each new one may ask for an approval.
    session: Mutex<Option<Session>>,
}

struct Session {
    child: Child,
    stdin: ChildStdin,
    output: Receiver<Vec<u8>>,
    errors: process::Reader,
    token: String,
}

impl Drop for Session {
    fn drop(&mut self) {
        process::stop_tree(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Shell {
    pub fn new(catalog: Arc<Catalog>, route: Route) -> Self {
        Self { catalog, route, session: Mutex::new(None) }
    }

    pub fn accepts_sudo(&self) -> bool {
        matches!(self.route.hops.last(), Some(Hop::Ssh { .. } | Hop::Wsl { .. }))
    }

    /// A process at the end of the route that runs a script on its own connection.
    pub fn command(&self, script: &str) -> Result<Command, FilesError> {
        let mut command = terminal::background(&self.catalog, &self.route, &["sh".into(), "-c".into(), script.into()])?;
        process::hide(&mut command);
        Ok(command)
    }

    fn connect(&self) -> Result<Session, FilesError> {
        let mut command = terminal::background(&self.catalog, &self.route, &["sh".into()])?;
        process::hide(&mut command);
        let mut child =
            command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|source| {
                LiveError::Start { program: command.get_program().to_string_lossy().into_owned(), source }
            })?;
        let stdin = child.stdin.take().expect("stdin is piped");
        let mut stdout = child.stdout.take().expect("stdout is piped");
        let errors = process::collect(child.stderr.take().expect("stderr is piped"));
        let (sender, output) = channel();
        thread::spawn(move || {
            let mut chunk = [0; 8192];
            while let Ok(n @ 1..) = stdout.read(&mut chunk) {
                if sender.send(chunk[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut session = Session { child, stdin, output, errors, token: Uuid::new_v4().simple().to_string() };
        // Whatever the profile of the user prints comes before this answer.
        session.run(":")?;
        Ok(session)
    }

    /// Runs a script, and gives what it printed.
    fn run(&self, script: &str) -> Result<String, FilesError> {
        let mut slot = self.session.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_mut().is_some_and(|s| !matches!(s.child.try_wait(), Ok(None))) {
            *slot = None;
        }
        let session = match &mut *slot {
            Some(session) => session,
            empty => empty.insert(self.connect()?),
        };
        match session.run(script) {
            Ok((0, output)) => Ok(output),
            Ok((EXISTS, _)) => Err(FilesError::Exists),
            Ok((_, output)) => Err(FilesError::Failed(reason(&output))),
            // Not repeated: nobody knows whether it had an effect.
            Err(error) => {
                *slot = None;
                Err(error)
            }
        }
    }

    pub fn start(&self) -> Result<Start, FilesError> {
        let output = self.run(
            "cd 2>/dev/null; pwd\n[ -r /proc/mounts ] || exit 0\n\
             while read -r _ dir type _; do case $type in nfs*) printf '%s\\n' \"$dir\";; esac; done </proc/mounts",
        )?;
        let mut lines = output.lines().map(String::from);
        // The kernel writes spaces in octal.
        Ok(Start {
            home: lines.next().filter(|h| h.starts_with('/')).unwrap_or("/".into()),
            mounts: lines.map(|m| m.replace("\\040", " ")).collect(),
        })
    }

    pub fn list(&self, dir: &str) -> Result<Vec<FileEntry>, FilesError> {
        // A name can contain anything but a slash, line breaks included, so a random text begins each entry.
        let token = Uuid::new_v4().simple().to_string();
        let output = self.run(&format!(
            "cd -- {} || exit 1\n\
             [ -r . ] || {{ echo 'Permission denied'; exit 1; }}\n\
             stat -c %n . >/dev/null 2>&1 || {{ echo 'stat -c does not work on this system'; exit 1; }}\n\
             find . -maxdepth 1 -mindepth 1 -exec stat -c '{token}/%f/%s/%Y/%U/%n' {{}} + 2>/dev/null\n\
             find . -maxdepth 1 -mindepth 1 -type l -exec stat -L -c '{token}/%f/%s/%Y//%n' {{}} + 2>/dev/null\n\
             exit 0",
            quote(dir)
        ))?;
        Ok(entries(&output, &token))
    }

    pub fn version(&self, path: &str) -> Result<Option<String>, FilesError> {
        let path = quote(path);
        let output = self.run(&format!("if [ -e {path} ]; then stat -L -c '%s:%i:%z' -- {path}; fi"))?;
        Ok(Some(output.trim().to_string()).filter(|v| !v.is_empty()))
    }

    pub fn make_dir(&self, path: &str) -> Result<(), FilesError> {
        self.run(&format!("mkdir -- {}", quote(path))).map(drop)
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<(), FilesError> {
        let (from, to) = (quote(from), quote(to));
        self.run(&format!("{}\nmv -- {from} {to}", refuse_existing(&to))).map(drop)
    }

    pub fn delete(&self, path: &str) -> Result<(), FilesError> {
        if path.trim_matches('/').is_empty() {
            return Err(FilesError::Unsupported("deleting everything"));
        }
        self.run(&format!("rm -rf -- {}", quote(path))).map(drop)
    }

    /// Puts an unpacked directory in its place, and removes the temporary one.
    pub fn place_dir(&self, temporary: &str, name: &str, target: &str) -> Result<(), FilesError> {
        let (inner, target) = (quote(&format!("{temporary}/{name}")), quote(target));
        self.run(&format!("{}\nmv -- {inner} {target} && rmdir -- {}", refuse_existing(&target), quote(temporary)))
            .map(drop)
    }
}

impl Session {
    fn run(&mut self, script: &str) -> Result<(i32, String), FilesError> {
        let token = &self.token;
        let script = format!("(\n{script}\n) </dev/null 2>&1; printf '\\n%s %s\\n' {token} \"$?\"\n");
        let sent = self.stdin.write_all(script.as_bytes()).and_then(|()| self.stdin.flush());
        let (start, mark) = (Instant::now(), format!("\n{token} ").into_bytes());
        let mut output = Vec::new();
        loop {
            // The answer is short: only the end can hold the mark.
            let found = output.windows(mark.len()).rposition(|w| w == mark);
            if let Some(at) = found
                && let Some(code) = output[at + mark.len()..].strip_suffix(b"\n")
            {
                let code = std::str::from_utf8(code).ok().and_then(|c| c.parse().ok()).unwrap_or(1);
                return Ok((code, String::from_utf8_lossy(&output[..at]).into_owned()));
            }
            match self.output.recv_timeout(TIMEOUT.saturating_sub(start.elapsed())) {
                Ok(chunk) if sent.is_ok() => output.extend(chunk),
                Err(RecvTimeoutError::Timeout) => return Err(FilesError::Timeout),
                _ => {
                    let errors = process::finish(&self.errors);
                    return Err(FilesError::Failed(reason(&String::from_utf8_lossy(&errors))));
                }
            }
        }
    }
}

fn refuse_existing(quoted: &str) -> String {
    format!("if [ -e {quoted} ] || [ -L {quoted} ]; then exit {EXISTS}; fi")
}

fn entries(output: &str, token: &str) -> Vec<FileEntry> {
    let mut out: Vec<FileEntry> = Vec::new();
    for record in output.split(&format!("{token}/")).skip(1) {
        let mut fields = record.strip_suffix('\n').unwrap_or(record).splitn(5, '/');
        let mut next = || fields.next().unwrap_or_default();
        let (mode, size, time, owner, path) = (next(), next(), next(), next(), next());
        let (Ok(mode), Some(name)) = (u32::from_str_radix(mode, 16), path.strip_prefix("./")) else { continue };
        if !super::is_name(name) {
            continue;
        }
        let kind = match mode & 0o170_000 {
            0o040_000 => FileKind::Dir,
            0o100_000 => FileKind::File,
            _ => FileKind::Special,
        };
        let size = if kind == FileKind::File { size.parse().unwrap_or(0) } else { 0 };
        let modified = time.parse().ok();
        // The second time, a link shows what it leads to.
        match out.iter_mut().find(|e| e.link && e.name == name) {
            Some(link) => (link.kind, link.size, link.modified) = (kind, size, modified),
            None => out.push(FileEntry {
                name: name.into(),
                kind,
                link: mode & 0o170_000 == 0o120_000,
                size,
                modified,
                owner: owner.into(),
            }),
        }
    }
    out
}

/// Prints a line with `token`, the size and the version, then the content.
pub fn read_script(path: &str, token: &str) -> String {
    let path = quote(path);
    format!(
        "[ -f {path} ] || {{ echo 'it is not a file, or it does not exist' >&2; exit 1; }}\n\
         printf '%s ' {token}; stat -L -c '%s %s:%i:%z' -- {path} || exit 1\nexec cat -- {path}"
    )
}

/// Enters a new directory `t` in `b` that nobody else can touch.
///
/// With `sudo`, whoever owns `b` could put a link in place of a file while root
/// writes to it. Only the names inside this directory are safe, and only from
/// within: the directory itself can still be exchanged.
const PRIVATE: &str = r#"t=$(mktemp -d "$b/.shellgate.XXXXXX") || exit 1
trap 'exit 1' HUP INT TERM PIPE
cd -- "$t" || exit 1
case $(stat -c %u:%a .) in "$(id -u):700" | "$(id -u):2700") ;; *) echo 'the temporary folder is not safe' >&2; exit 1 ;; esac"#;

/// Reads `size` bytes from its input and replaces a file in one step.
///
/// The original stays as it is until everything has arrived. It answers with
/// `token` and the new version.
pub fn write_script(path: &str, size: u64, expected: &Expected, token: &str) -> String {
    let wanted = match expected {
        Expected::Nothing => String::new(),
        Expected::Version(version) => version.clone(),
        Expected::Anything => "any".into(),
    };
    format!(
        r#"p={path}; want={wanted}
# A link stays a link: its target changes.
if [ -L "$p" ]; then p=$(readlink -f -- "$p") || {{ echo 'the link leads nowhere' >&2; exit 1; }}; fi
if [ -d "$p" ]; then echo 'it is a directory' >&2; exit 1; fi
check() {{
  have=
  if [ -e "$p" ]; then have=$(stat -c '%s:%i:%z' -- "$p") || exit 1; fi
  if [ "$want" != any ] && [ "$have" != "$want" ]; then
    if [ -z "$want" ]; then exit {EXISTS}; else exit {CHANGED}; fi
  fi
}}
check
b=${{p%/*}}
{PRIVATE}
trap 'rm -f content; cd /; rmdir -- "$t"' EXIT
cat >content || exit 1
if [ "$(stat -c %s content)" != {size} ]; then echo 'the transfer stopped before the end' >&2; exit 1; fi
check
if [ -n "$have" ]; then
  o=$(stat -c %u:%g -- "$p") && m=$(stat -c %a -- "$p") || exit 1
  if [ "$(stat -c %u:%g content)" != "$o" ]; then
    chown "$o" content 2>/dev/null || {{ echo 'only root can keep the owner of this file' >&2; exit 1; }}
  fi
  chmod "$m" content || exit 1
fi
mv -f content "$p" || exit 1
printf '%s ' {token}; stat -c '%s:%i:%z' -- "$p""#,
        path = quote(path),
        wanted = quote(&wanted),
    )
}

/// Prints a line with `token`, then an archive with a directory. `token` on the
/// standard error means that the archive is whole: some programs lose the end
/// of the output and still report success. Without `COPYFILE_DISABLE` the `tar` of macOS
/// adds a `._` file for each one with extended attributes.
pub fn pack_script(dir: &str, name: &str, token: &str) -> String {
    let name = quote(&format!("./{name}"));
    format!(
        "cd -- {} || exit 1\n[ -e {name} ] || {{ echo 'it does not exist' >&2; exit 1; }}\necho {token}\nCOPYFILE_DISABLE=1 tar -cf - {name} && echo {token} >&2",
        quote(dir)
    )
}

/// Unpacks its input in a new directory, whose path follows `token` in the answer.
pub fn unpack_script(dir: &str, token: &str) -> String {
    format!(
        r#"b={}
{PRIVATE}
# A program that runs as its owner must not become one of root here.
plain() {{
  if command -v find >/dev/null; then find . -type f -exec chmod u-s,g-s {{}} +; else chmod -R u-s,g-s .; fi
}}
if tar -xof - && plain; then printf '%s %s\n' {token} "$t"; else cd /; rm -rf -- "$t"; exit 1; fi"#,
        quote(dir.strip_suffix('/').unwrap_or(dir))
    )
}

/// Skips what a profile prints, up to the line that begins with `token`, and gives the rest of it.
pub fn skip_to(token: &str, output: &mut BufReader<impl Read>) -> std::io::Result<Option<String>> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if output.read_until(b'\n', &mut line)? == 0 {
            return Ok(None);
        }
        // What comes before may lack its line break.
        let text = String::from_utf8_lossy(&line);
        if let Some((_, rest)) = text.split_once(token) {
            return Ok(Some(rest.trim().into()));
        }
    }
}

pub fn failure(code: Option<i32>, errors: &str) -> FilesError {
    match code {
        Some(EXISTS) => FilesError::Exists,
        Some(CHANGED) => FilesError::Changed,
        _ => FilesError::Failed(reason(errors)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn packs_no_files_of_macos() {
        let dir = tempfile::tempdir().unwrap();
        let run = |script: &str| {
            let output =
                std::process::Command::new("/bin/sh").arg("-c").arg(script).current_dir(&dir).output().unwrap();
            assert!(output.status.success());
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        run("mkdir d && echo a > d/a && /usr/bin/xattr -w user.lab 1 d/a");
        let script = pack_script(&dir.path().to_string_lossy(), "d", "T");
        // Its own `tar` does not list them.
        assert!(!run(&script).contains("._a"));
    }

    #[test]
    fn reads_odd_names() {
        let text = "T/41ed/4096/1700000000/root/./sub\nT/81a4/12/1700000001/u/./a\nb\n\
            T/a1ff/3/1700000002/u/./link\nT/a1ff/3/1700000002/u/./broken\nT/41ed/4096/1700000003//./link\n";
        let found = entries(text, "T");
        let short: Vec<_> = found.iter().map(|e| (e.name.as_str(), e.kind, e.link, e.size)).collect();
        assert_eq!(
            short,
            [
                ("sub", FileKind::Dir, false, 0),
                ("a\nb", FileKind::File, false, 12),
                ("link", FileKind::Dir, true, 0),
                ("broken", FileKind::Special, true, 0),
            ]
        );
        assert_eq!((found[0].owner.as_str(), found[2].modified), ("root", Some(1_700_000_003)));
    }
}
