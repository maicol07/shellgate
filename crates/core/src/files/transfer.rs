//! Copies between any two systems. The target appears, or changes, only when everything has arrived.

use std::{
    fs::File,
    io::{self, BufReader, Cursor, PipeWriter, Read, Write},
    path::{Component, Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
};

use tar::{Archive, Builder, EntryType};
use tempfile::NamedTempFile;
use uuid::Uuid;

use super::{Backend, Files, FilesError, bucket, local, shell};
use crate::{live::LiveError, process};

const CHUNK: usize = 128 * 1024;
/// Files such as those of `/proc` say that they are empty.
const MAX_UNKNOWN: u64 = 16 << 20;

/// What the target must be for a copy to replace it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expected {
    Nothing,
    /// The one that [`Files::version`] gave.
    Version(String),
    Anything,
}

/// The state of a copy, to read or stop it from another thread.
#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    /// Zero when it is not known.
    total: AtomicU64,
    cancelled: AtomicBool,
    children: Mutex<Vec<u32>>,
}

impl Progress {
    pub fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        // A process that waits for the network would not notice.
        self.children().drain(..).for_each(process::stop_tree);
    }

    fn check(&self) -> Result<(), FilesError> {
        if self.cancelled.load(Ordering::SeqCst) { Err(FilesError::Cancelled) } else { Ok(()) }
    }

    fn children(&self) -> std::sync::MutexGuard<'_, Vec<u32>> {
        self.children.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// One of the programs that a copy needs.
struct Running<'a> {
    child: Child,
    errors: process::Reader,
    progress: &'a Progress,
}

impl<'a> Running<'a> {
    fn start(command: &mut Command, progress: &'a Progress) -> Result<Self, FilesError> {
        progress.check()?;
        process::hide(command);
        let started = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
        let mut child = started.map_err(|source| LiveError::Start {
            program: command.get_program().to_string_lossy().into_owned(),
            source,
        })?;
        let errors = process::collect(child.stderr.take().expect("stderr is piped"));
        progress.children().push(child.id());
        // Cancelled between the first check and the line above.
        progress.check().inspect_err(|_| process::stop_tree(child.id()))?;
        Ok(Self { child, errors, progress })
    }

    /// The exit code, and what it wrote on the standard error.
    fn finish(mut self) -> Result<(Option<i32>, String), FilesError> {
        let status = self.child.wait().map_err(|e| local::error("", e))?;
        self.progress.check()?;
        Ok((status.code(), String::from_utf8_lossy(&process::finish(&self.errors)).into_owned()))
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let id = self.child.id();
        // Windows gives the numbers of ended processes to others.
        self.progress.children().retain(|c| *c != id);
        if matches!(self.child.try_wait(), Ok(None)) {
            process::stop_tree(id);
            let _ = self.child.wait();
        }
    }
}

/// Something to read, and what tells whether it really ended.
struct Source<'a> {
    content: Box<dyn Read + Send>,
    size: u64,
    running: Option<Running<'a>>,
    /// What the program must have written on the standard error in the end.
    end: Option<String>,
}

impl Source<'_> {
    fn finish(self) -> Result<(), FilesError> {
        // Otherwise a program with something left to write would never end.
        drop(self.content);
        match self.running.map(Running::finish).transpose()? {
            None => Ok(()),
            Some((Some(0), errors)) if self.end.is_none_or(|end| errors.contains(&end)) => Ok(()),
            Some((Some(0), _)) => Err(FilesError::Incomplete),
            Some((code, errors)) => Err(shell::failure(code, &errors)),
        }
    }
}

/// Copies one file and gives the version of the new one.
pub fn copy_file(
    from: &Files,
    path: &str,
    to: &Files,
    target: &str,
    expected: &Expected,
    progress: &Progress,
) -> Result<String, FilesError> {
    read_file(from, path, progress).and_then(|(source, _)| write_file(source, to, target, expected, progress))
}

/// Like [`copy_file`] to a new file of this PC, but gives the version of the original.
pub(super) fn fetch(from: &Files, path: &str, target: &str, progress: &Progress) -> Result<String, FilesError> {
    let (source, version) = read_file(from, path, progress)?;
    write_file(source, &Files::local(), target, &Expected::Nothing, progress)?;
    Ok(version)
}

/// The content of a file, if it is a text of at most `longest` bytes.
pub fn read_text(from: &Files, path: &str, longest: u64) -> Result<String, FilesError> {
    let progress = Progress::default();
    let (mut source, _) = read_file(from, path, &progress)?;
    if source.size > longest {
        return Err(FilesError::Unsupported("the file is too long"));
    }
    let mut content = Vec::new();
    source.content.read_to_end(&mut content).map_err(|e| local::error(path, e))?;
    if content.len() as u64 != source.size {
        return Err(FilesError::Incomplete);
    }
    source.finish()?;
    String::from_utf8(content).map_err(|_| FilesError::Unsupported("the file is not a text"))
}

/// Writes a whole file, like [`copy_file`].
pub fn write_text(to: &Files, target: &str, text: &str, expected: &Expected) -> Result<String, FilesError> {
    let content = Cursor::new(text.as_bytes().to_vec());
    let source = Source { size: text.len() as u64, content: Box::new(content), running: None, end: None };
    write_file(source, to, target, expected, &Progress::default())
}

fn read_file<'a>(from: &Files, path: &str, progress: &'a Progress) -> Result<(Source<'a>, String), FilesError> {
    let (mut source, version) = match &from.0 {
        Backend::Local => {
            let file = File::open(path).map_err(|e| local::error(path, e))?;
            let metadata = file.metadata().map_err(|e| local::error(path, e))?;
            let source = Source { size: metadata.len(), content: Box::new(file), running: None, end: None };
            (source, local::version_of(&metadata))
        }
        Backend::Shell(shell) => {
            let token = token();
            let (source, line) = read_from(&mut shell.command(&shell::read_script(path, &token))?, &token, progress)?;
            let (size, version) = line.split_once(' ').unwrap_or_default();
            let size = size.parse().map_err(|_| FilesError::Failed(line.clone()))?;
            (Source { size, ..source }, version.to_string())
        }
        Backend::Bucket(bucket) => {
            let head = bucket.head(path)?.ok_or_else(|| FilesError::Failed("it does not exist".into()))?;
            let mut running = Running::start(bucket.read(path)?.stdin(Stdio::null()), progress)?;
            let content = Box::new(running.child.stdout.take().expect("stdout is piped"));
            (Source { content, size: head.size, running: Some(running), end: None }, head.version)
        }
    };
    if source.size == 0 {
        let mut content = Vec::new();
        source.content.by_ref().take(MAX_UNKNOWN).read_to_end(&mut content).map_err(|e| local::error(path, e))?;
        source.size = content.len() as u64;
        source.finish()?;
        source =
            Source { size: content.len() as u64, content: Box::new(Cursor::new(content)), running: None, end: None };
    }
    progress.total.store(source.size, Ordering::Relaxed);
    Ok((source, version))
}

/// Starts a script that says `token` before the content, and gives the rest of that line.
fn read_from<'a>(
    command: &mut Command,
    token: &str,
    progress: &'a Progress,
) -> Result<(Source<'a>, String), FilesError> {
    let mut running = Running::start(command.stdin(Stdio::null()), progress)?;
    let mut content = BufReader::with_capacity(CHUNK, running.child.stdout.take().expect("stdout is piped"));
    let line = shell::skip_to(token, &mut content).map_err(|e| local::error("", e))?;
    let source = Source { content: Box::new(content), size: 0, running: Some(running), end: None };
    match line {
        Some(line) => Ok((source, line)),
        None => Err(source.finish().err().unwrap_or(FilesError::Incomplete)),
    }
}

fn write_file(
    source: Source,
    to: &Files,
    target: &str,
    expected: &Expected,
    progress: &Progress,
) -> Result<String, FilesError> {
    match &to.0 {
        Backend::Local => {
            let path = Path::new(target);
            local::check_name(&path.file_name().unwrap_or_default().to_string_lossy())?;
            check_local(target, expected)?;
            let mut temporary = receive(source, path.parent().unwrap_or(path), progress)?;
            temporary.flush().map_err(|e| local::error(target, e))?;
            check_local(target, expected)?;
            let placed = match expected {
                Expected::Nothing => temporary.persist_noclobber(path),
                _ => temporary.persist(path),
            };
            let placed = placed.map_err(|e| local::error(target, e.error))?;
            Ok(local::version_of(&placed.metadata().map_err(|e| local::error(target, e))?))
        }
        Backend::Shell(shell) => {
            let token = token();
            let script = shell::write_script(target, source.size, expected, &token);
            let mut sink = Sink::start(&mut shell.command(&script)?, progress)?;
            sink.send(source, progress)?;
            let answer = sink.finish()?;
            let version = answer.split_once(&token).map(|(_, version)| version.trim().to_string());
            version.filter(|v| !v.is_empty()).ok_or(FilesError::Incomplete)
        }
        Backend::Bucket(bucket) => {
            // The `aws` program needs a file to send with a condition.
            let temporary = receive(source, &std::env::temp_dir(), progress)?;
            let mut command = bucket.write(target, temporary.path(), expected)?;
            // How much it has sent is not known.
            progress.total.store(0, Ordering::Relaxed);
            let mut running = Running::start(command.stdin(Stdio::null()), progress)?;
            let output = process::collect(running.child.stdout.take().expect("stdout is piped"));
            match running.finish()? {
                (Some(0), _) => bucket::written_version(&process::finish(&output)),
                (_, errors) => Err(match bucket::failure(&errors) {
                    FilesError::Changed if *expected == Expected::Nothing => FilesError::Exists,
                    error => error,
                }),
            }
        }
    }
}

fn check_local(target: &str, expected: &Expected) -> Result<(), FilesError> {
    match (expected, local::version(target)?) {
        (Expected::Anything, _) | (Expected::Nothing, None) => Ok(()),
        (Expected::Nothing, Some(_)) => Err(FilesError::Exists),
        (Expected::Version(wanted), present) if present.as_ref() == Some(wanted) => Ok(()),
        (Expected::Version(_), _) => Err(FilesError::Changed),
    }
}

/// Writes a whole file in a temporary one of this PC.
fn receive(mut source: Source, dir: &Path, progress: &Progress) -> Result<NamedTempFile, FilesError> {
    let error = |e| local::error(&dir.to_string_lossy(), e);
    let mut temporary = tempfile::Builder::new().prefix(".shellgate").tempfile_in(dir).map_err(error)?;
    let size = source.size;
    let count = pump(&mut source.content.by_ref().take(size), &mut temporary, progress)?.map_err(error)?;
    // A file that grew does not fit, and its program complains.
    source.finish().or_else(|e| if count == size && !matches!(e, FilesError::Cancelled) { Ok(()) } else { Err(e) })?;
    if count == size { Ok(temporary) } else { Err(FilesError::Incomplete) }
}

/// A script that reads what is sent to it.
struct Sink<'a> {
    input: Option<ChildStdin>,
    output: process::Reader,
    running: Running<'a>,
}

impl<'a> Sink<'a> {
    fn start(command: &mut Command, progress: &'a Progress) -> Result<Self, FilesError> {
        let mut running = Running::start(command.stdin(Stdio::piped()), progress)?;
        let input = running.child.stdin.take();
        let output = process::collect(running.child.stdout.take().expect("stdout is piped"));
        Ok(Self { input, output, running })
    }

    /// Sends the declared size at most: a log may grow in the meantime.
    fn send(&mut self, mut source: Source, progress: &Progress) -> Result<(), FilesError> {
        let mut input = self.input.take().expect("sent only once");
        let size = source.size;
        match pump(&mut source.content.by_ref().take(size), &mut input, progress)? {
            // It ended early, and its answer says why.
            Err(_) => Ok(()),
            Ok(count) if count == size => Ok(()),
            Ok(_) => Err(source.finish().err().unwrap_or(FilesError::Incomplete)),
        }
    }

    fn finish(mut self) -> Result<String, FilesError> {
        drop(self.input.take());
        match self.running.finish()? {
            (Some(0), _) => Ok(String::from_utf8_lossy(&process::finish(&self.output)).into_owned()),
            (code, errors) => Err(shell::failure(code, &errors)),
        }
    }
}

/// Copies until the end. The inner error is of the writer.
fn pump(from: &mut impl Read, to: &mut impl Write, progress: &Progress) -> Result<io::Result<u64>, FilesError> {
    let (mut chunk, mut count) = (vec![0; CHUNK], 0);
    loop {
        progress.check()?;
        let n = match from.read(&mut chunk) {
            Ok(0) => return Ok(to.flush().map(|()| count)),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                progress.check()?;
                return Err(local::error("", e));
            }
        };
        if let Err(e) = to.write_all(&chunk[..n]) {
            progress.check()?;
            return Ok(Err(e));
        }
        count += n as u64;
        progress.done.fetch_add(n as u64, Ordering::Relaxed);
    }
}

/// Copies a directory, which must not exist yet in `into`. Gives what was left out:
/// links and special files, when the target is this PC.
pub fn copy_dir(
    from: &Files,
    dir: &str,
    name: &str,
    to: &Files,
    into: &str,
    progress: &Progress,
) -> Result<Vec<String>, FilesError> {
    let (origin, target) = (from.join(dir, name), to.place(into, name)?);
    // It would never end. Two connections to the same system are not recognized.
    if (std::ptr::eq(from, to) || (from.is_local() && to.is_local())) && Path::new(into).starts_with(&origin) {
        return Err(FilesError::Unsupported("copying a folder into itself"));
    }
    if to.version(&target)?.is_some() {
        return Err(FilesError::Exists);
    }
    let token = token();
    let mut packing = None;
    let mut source = match &from.0 {
        Backend::Local => {
            let (reader, writer) = io::pipe().map_err(|e| local::error(dir, e))?;
            packing = Some(pack(Path::new(dir).join(name), name.into(), writer));
            Source { content: Box::new(reader), size: 0, running: None, end: None }
        }
        Backend::Shell(shell) => {
            let mut command = shell.command(&shell::pack_script(dir, name, &token))?;
            Source { end: Some(token.clone()), ..read_from(&mut command, &token, progress)?.0 }
        }
        Backend::Bucket(_) => return Err(FilesError::Unsupported("folders of a bucket")),
    };
    // The temporary directory is not in place until the source says that this is all.
    let finish = |source: Source, packing: Option<JoinHandle<io::Result<()>>>| {
        source.finish()?;
        match packing.map(|p| p.join().expect("packing does not panic")) {
            Some(Err(error)) => Err(local::error(dir, error)),
            _ => Ok(()),
        }
    };
    match &to.0 {
        Backend::Local => {
            let error = |e| local::error(into, e);
            let temporary = tempfile::Builder::new().prefix(".shellgate").tempdir_in(into).map_err(error)?;
            let mut counted = Counted { inner: &mut source.content, progress };
            let skipped = unpack(&mut counted, temporary.path());
            let skipped = skipped.map_err(|e| progress.check().err().unwrap_or(e))?;
            io::copy(&mut counted, &mut io::sink()).map_err(error)?;
            finish(source, packing)?;
            local::rename(&temporary.path().join(name).to_string_lossy(), &target)?;
            Ok(skipped)
        }
        Backend::Shell(shell) => {
            let mut sink = Sink::start(&mut shell.command(&shell::unpack_script(into, &token))?, progress)?;
            let mut input = sink.input.take().expect("a new script has its input");
            let sent = pump(&mut source.content, &mut input, progress)?;
            drop(input);
            let answer = sink.finish()?;
            let unpacked = answer.split_once(&token).map(|(_, path)| path.trim().to_string());
            let unpacked = unpacked.filter(|p| p.starts_with('/')).ok_or(FilesError::Incomplete)?;
            let placed = sent
                .map_err(|e| local::error(into, e))
                .and_then(|_| finish(source, packing))
                .and_then(|()| shell.place_dir(&unpacked, name, &target));
            if placed.is_err() {
                // The first error is the one that matters.
                let _ = shell.delete(&unpacked);
            }
            placed.map(|()| Vec::new())
        }
        Backend::Bucket(_) => Err(FilesError::Unsupported("folders of a bucket")),
    }
}

fn pack(dir: PathBuf, name: String, output: PipeWriter) -> JoinHandle<io::Result<()>> {
    thread::spawn(move || {
        let mut archive = Builder::new(output);
        archive.follow_symlinks(false);
        archive.append_dir_all(name, dir)?;
        archive.into_inner()?.flush()
    })
}

struct Counted<'a, R> {
    inner: R,
    progress: &'a Progress,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.progress.check().map_err(io::Error::other)?;
        let n = self.inner.read(buffer)?;
        self.progress.done.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// Unpacks what Windows can hold, and gives the names of the rest.
///
/// Links are left out: they need special rights here, and could lead elsewhere.
fn unpack(archive: impl Read, into: &Path) -> Result<Vec<String>, FilesError> {
    let error = |e| local::error(&into.to_string_lossy(), e);
    let mut skipped = Vec::new();
    for entry in Archive::new(archive).entries().map_err(error)? {
        let mut entry = entry.map_err(error)?;
        let shown = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let mut path = into.to_path_buf();
        for part in shown.split('/').filter(|p| !p.is_empty() && *p != ".") {
            local::check_name(part)?;
            path.push(part);
        }
        debug_assert!(path.components().all(|c| c != Component::ParentDir));
        match entry.header().entry_type() {
            EntryType::Directory => std::fs::create_dir_all(&path).map_err(error)?,
            // Here two names that differ only in the case are the same file.
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse if !path.exists() => {
                std::fs::create_dir_all(path.parent().unwrap_or(into)).map_err(error)?;
                entry.unpack(&path).map_err(error)?;
            }
            EntryType::XGlobalHeader => {}
            _ => skipped.push(shown),
        }
    }
    Ok(skipped)
}

fn token() -> String {
    Uuid::new_v4().simple().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(names: &[(&str, EntryType)]) -> Vec<u8> {
        let mut out = Builder::new(Vec::new());
        for (name, kind) in names {
            let mut header = tar::Header::new_gnu();
            // Written by hand: the library refuses these names.
            header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
            header.set_entry_type(*kind);
            header.set_size(if *kind == EntryType::Regular { 2 } else { 0 });
            if *kind == EntryType::Symlink {
                header.set_link_name("C:/").unwrap();
            }
            header.set_cksum();
            out.append(&header, if *kind == EntryType::Regular { &b"hi"[..] } else { &[] }).unwrap();
        }
        out.into_inner().unwrap()
    }

    #[test]
    fn copies_only_inside() {
        let dir = tempfile::tempdir().unwrap();
        let (files, progress) = (Files::local(), Progress::default());
        let into = dir.path().join("in");
        std::fs::create_dir(&into).unwrap();
        let into = into.to_string_lossy();
        // Plain names on Linux.
        for name in [r"..\..\x", r"C:\x", r"\\host\share", "..", "a/b"] {
            assert!(matches!(files.place(&into, name), Err(FilesError::BadName(_))), "{name}");
            let copied = copy_dir(&files, &into, name, &files, &into, &progress);
            assert!(matches!(copied, Err(FilesError::BadName(_))), "{name}");
        }
    }

    #[test]
    fn unpacks_only_inside() {
        use EntryType::{Directory, Regular, Symlink};
        let dir = tempfile::tempdir().unwrap();
        let into = dir.path().join("in");
        std::fs::create_dir(&into).unwrap();
        for bad in ["d/../../x", r"..\x", "C:/x", "d/a:b", "d/nul"] {
            assert!(unpack(&archive(&[(bad, Regular)])[..], &into).is_err(), "{bad}");
        }
        let good = [("d", Directory), ("d/l", Symlink), ("d/l/x", Regular), ("./d/a", Regular), ("d/A", Regular)];
        assert_eq!(unpack(&archive(&good)[..], &into).unwrap(), ["d/l", "d/A"]);
        assert!(into.join("d/l/x").is_file() && !Path::new("C:/x").exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn keeps_local_files_that_changed() {
        let (dir, files, progress) = (tempfile::tempdir().unwrap(), Files::local(), Progress::default());
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        std::fs::write(path("a"), "one").unwrap();
        let copy = |expected: &Expected| copy_file(&files, &path("a"), &files, &path("b"), expected, &progress);
        let version = copy(&Expected::Nothing).unwrap();
        assert!(matches!(copy(&Expected::Nothing), Err(FilesError::Exists)));
        std::fs::write(path("b"), "mine!").unwrap();
        assert!(matches!(copy(&Expected::Version(version)), Err(FilesError::Changed)));
        assert_eq!(std::fs::read(path("b")).unwrap(), b"mine!");
        copy(&Expected::Anything).unwrap();
        assert_eq!(std::fs::read(path("b")).unwrap(), b"one");

        std::fs::create_dir_all(path("d/e")).unwrap();
        std::fs::write(path("d/e/f"), "deep").unwrap();
        std::fs::create_dir(path("out")).unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        assert!(copy_dir(&files, &root, "d", &files, &path("out"), &progress).unwrap().is_empty());
        assert_eq!(std::fs::read(path("out/d/e/f")).unwrap(), b"deep");
        assert!(matches!(copy_dir(&files, &root, "d", &files, &path("out"), &progress), Err(FilesError::Exists)));
        progress.cancel();
        assert!(matches!(copy(&Expected::Anything), Err(FilesError::Cancelled)));
        // Nothing temporary is left.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 4);
    }
}
