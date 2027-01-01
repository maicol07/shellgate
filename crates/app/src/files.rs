//! Two panes with the files of any two systems, and the copies between them.

use std::{
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, mpsc},
    time::Duration,
};

use gpui::{
    AnyElement, AsyncApp, Bounds, ClipboardEntry, Context, DragMoveEvent, Empty, ExternalPaths, FocusHandle,
    IntoElement, MouseButton, ParentElement, Point, SharedString, Styled, Task, WeakEntity, Window, div, prelude::*,
    px,
};
use gpui_winui::{
    AutoSuggestBox, Button, CheckBox, ContentDialog, ContentDialogButton, ContentDialogResult, FontIcon, InfoBar,
    InfoBarSeverity, ListView, ProgressBar, ProgressRing, ScrollViewer, SelectionMode, TextBox, icons::glyphs,
};
use jiff::{Timestamp, tz::TimeZone};
use shellgate_core::{
    Edit, Expected, FileEntry, FileKind, Files, FilesError, Item, Progress, Start, copy_dir, copy_file, editors, pick,
};

use crate::{
    exchange::{self, Offer, Staged},
    hub::{Colors, Hub, icon_button, production},
    staging, text,
};

const ROW_HEIGHT: f32 = 32.0;
const SUGGESTIONS: usize = 30;
/// How often progress is shown.
const TICK: Duration = Duration::from_millis(200);
/// How often the files open in an editor are looked at.
const WATCH: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Browser {
    /// The system whose tab shows the panes.
    owner: String,
    panes: [Pane; 2],
    /// Those of the other tabs.
    others: HashMap<String, [Pane; 2]>,
    transfers: Vec<Transfer>,
    edits: Vec<Editing>,
    ask: Option<Ask>,
    /// For the ids of transfers and edits.
    count: usize,
    ticking: bool,
    /// What the mouse is dragging, also when it is outside the window.
    dragged: Option<Picked>,
    /// What is on the clipboard, as long as its number is this one.
    copied: Option<(Picked, u32)>,
    focus: Option<[FocusHandle; 2]>,
    /// The list that takes the focus: the file that had it is no longer there.
    refocus: Option<usize>,
}

/// Files of one system, each with its directory.
#[derive(Clone)]
struct Picked {
    from: Arc<Files>,
    entries: Vec<(String, FileEntry)>,
}

/// A row that the mouse begins to drag.
struct DraggedRow {
    side: usize,
    index: usize,
}

struct Pane {
    /// `None` is this PC.
    id: Option<String>,
    name: SharedString,
    root: bool,
    files: Option<Arc<Files>>,
    /// The text of the box with the name, while the user writes.
    query: Option<SharedString>,
    path: String,
    typed: SharedString,
    places: Vec<String>,
    entries: Rc<Vec<FileEntry>>,
    truncated: bool,
    selected: Vec<usize>,
    loading: bool,
    error: Option<SharedString>,
    /// Grows with every request: the answers to the old ones are ignored.
    serial: usize,
}

impl Default for Pane {
    fn default() -> Self {
        Self {
            id: None,
            name: tr!("This PC"),
            root: false,
            files: None,
            query: None,
            path: String::new(),
            typed: "".into(),
            places: Vec::new(),
            entries: Rc::default(),
            truncated: false,
            selected: Vec::new(),
            loading: false,
            error: None,
            serial: 0,
        }
    }
}

struct Transfer {
    id: usize,
    label: SharedString,
    progress: Arc<Progress>,
    /// `None` while it is running.
    outcome: Option<SharedString>,
}

/// A file of another system, open in an editor of this PC.
struct Editing {
    id: usize,
    label: SharedString,
    files: Arc<Files>,
    /// The id of its system.
    system: Option<String>,
    edit: Edit,
    /// The version seen the last time: an editor may still be writing.
    seen: Option<String>,
    /// The version that the user chose not to send.
    declined: Option<String>,
    sending: bool,
    outcome: Option<SharedString>,
}

/// What to copy, and where. The systems stay the same if the panes change.
#[derive(Clone)]
struct Job {
    picked: Picked,
    to: Arc<Files>,
    into: String,
    system: SharedString,
    /// The id of the system, `None` for this PC.
    id: Option<String>,
    replace: bool,
}

/// The directory of a pane when a question was asked: it stays the same if the pane changes.
#[derive(Clone)]
struct Directory {
    owner: String,
    side: usize,
    files: Arc<Files>,
    path: String,
    system: SharedString,
    id: Option<String>,
}

enum Ask {
    Name { place: Directory, old: Option<String>, text: SharedString },
    Delete { place: Directory, entries: Vec<FileEntry> },
    Copy(Job),
    Send { edit: usize, version: String, conflict: bool },
}

impl Pane {
    fn chosen(&self) -> Vec<FileEntry> {
        self.selected.iter().filter_map(|i| self.entries.get(*i)).cloned().collect()
    }
}

impl Browser {
    /// A pane of a tab, unless the tab was closed.
    fn pane_of(&mut self, owner: &str, side: usize) -> Option<&mut Pane> {
        let panes = if self.owner == owner { Some(&mut self.panes) } else { self.others.get_mut(owner) };
        panes.map(|p| &mut p[side])
    }

    /// The copies and the open files go on.
    pub fn forget(&mut self, id: &str) {
        self.others.remove(id);
        if self.owner == id {
            (self.owner, self.panes) = Default::default();
        }
    }
}

impl Hub {
    /// Shows the files of a connection, next to those of this PC.
    pub fn browse(&mut self, item: &Item, cx: &mut Context<Self>) {
        let browser = &mut self.browser;
        browser.focus.get_or_insert_with(|| [cx.focus_handle(), cx.focus_handle()]);
        if browser.owner == item.id {
            return;
        }
        let known = browser.others.remove(&item.id);
        let is_known = known.is_some();
        let left = std::mem::replace(&mut browser.panes, known.unwrap_or_default());
        let owner = std::mem::replace(&mut browser.owner, item.id.clone());
        if !owner.is_empty() {
            browser.others.insert(owner, left);
        }
        if is_known {
            // Copies that ended in the meantime may have changed them.
            (0..2).for_each(|side| self.reload_pane(side, cx));
        } else {
            self.enter_system(0, None, cx);
            self.enter_system(1, Some(item), cx);
        }
    }

    /// `None` is this PC.
    fn enter_system(&mut self, side: usize, item: Option<&Item>, cx: &mut Context<Self>) {
        let serial = self.browser.panes[side].serial;
        self.browser.panes[side] = Pane { serial, ..Pane::default() };
        if let Some(item) = item {
            let pane = &mut self.browser.panes[side];
            (pane.id, pane.name) = (Some(item.id.clone()), item.name.clone().into());
        }
        self.connect(side, None, cx);
    }

    /// Opens the system of a pane, in `path` or where the user begins there.
    fn connect(&mut self, side: usize, path: Option<String>, cx: &mut Context<Self>) {
        let pane = &self.browser.panes[side];
        let (id, root, catalog) = (pane.id.clone(), pane.root, self.catalog.clone());
        self.load(side, cx, move || {
            let files = Arc::new(match (id, catalog) {
                (Some(id), Some(catalog)) => Files::open(catalog, &id, root)?,
                _ => Files::local(),
            });
            let Start { home, mounts } = files.start()?;
            let path = path.unwrap_or_else(|| home.clone());
            Ok((Some((files.clone(), [vec![home], mounts].concat())), files, path))
        });
    }

    fn go(&mut self, side: usize, path: String, cx: &mut Context<Self>) {
        match self.browser.panes[side].files.clone() {
            Some(files) => self.load(side, cx, move || Ok((None, files, path))),
            None => self.connect(side, Some(path), cx),
        }
    }

    /// Lists the directory that `find` gives, in the background.
    fn load(
        &mut self,
        side: usize,
        cx: &mut Context<Self>,
        find: impl FnOnce() -> Result<(Option<(Arc<Files>, Vec<String>)>, Arc<Files>, String), FilesError> + Send + 'static,
    ) {
        let pane = &mut self.browser.panes[side];
        (pane.loading, pane.error, pane.serial) = (true, None, pane.serial + 1);
        let (serial, owner) = (pane.serial, self.browser.owner.clone());
        let work = cx.background_spawn(async move {
            let (opened, files, path) = find()?;
            Ok::<_, FilesError>((opened, files.list(&path)?, path))
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                let is_shown = hub.browser.owner == owner;
                let pane = hub.browser.pane_of(&owner, side).filter(|p| p.serial == serial);
                let Some(pane) = pane else { return };
                pane.loading = false;
                match result {
                    Ok((opened, listing, path)) => {
                        if let Some((files, places)) = opened {
                            (pane.files, pane.places) = (Some(files), places);
                        }
                        // By name: the positions may be of other files now.
                        let kept = if pane.path == path { pane.chosen() } else { Vec::new() };
                        let is_kept = |e: &FileEntry| kept.iter().any(|k| k.name == e.name);
                        let entries = listing.entries.iter().enumerate();
                        pane.selected = entries.filter(|(_, e)| is_kept(e)).map(|(i, _)| i).collect();
                        (pane.entries, pane.truncated) = (Rc::new(listing.entries), listing.truncated);
                        let has_moved = pane.path != path && !pane.path.is_empty();
                        (pane.typed, pane.path) = (path.clone().into(), path);
                        if has_moved && is_shown {
                            hub.browser.refocus = Some(side);
                        }
                    }
                    Err(error) => pane.error = Some(text::files_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reload_pane(&mut self, side: usize, cx: &mut Context<Self>) {
        let path = self.browser.panes[side].path.clone();
        self.go(side, path, cx);
    }

    fn go_up(&mut self, side: usize, cx: &mut Context<Self>) {
        let pane = &self.browser.panes[side];
        if let Some(parent) = pane.files.as_ref().and_then(|f| f.parent(&pane.path)) {
            self.go(side, parent, cx);
        }
    }

    /// Enters a directory, or opens a file in the editor.
    fn open_entry(&mut self, side: usize, entry: &FileEntry, cx: &mut Context<Self>) {
        let pane = &self.browser.panes[side];
        let Some(files) = pane.files.clone() else { return };
        let path = files.join(&pane.path, &entry.name);
        match entry.kind {
            FileKind::Dir => self.go(side, path, cx),
            FileKind::File => self.edit(side, files, path, cx),
            FileKind::Special => {}
        }
    }

    /// Whether changes there need a confirmation. It is asked every time, because the tags may change;
    /// a system that is no longer known counts as one.
    fn is_production(&self, id: Option<&str>) -> bool {
        id.is_some_and(|id| self.items.iter().find(|i| i.id == id).is_none_or(|i| i.production))
    }

    fn directory(&self, side: usize) -> Option<Directory> {
        let pane = &self.browser.panes[side];
        Some(Directory {
            owner: self.browser.owner.clone(),
            side,
            files: pane.files.clone()?,
            path: pane.path.clone(),
            system: pane.name.clone(),
            id: pane.id.clone(),
        })
    }

    /// Runs a change in the background, then shows the directory again.
    fn alter(
        &mut self,
        Directory { owner, side, files, path, .. }: Directory,
        work: impl FnOnce(&Files, &str) -> Result<(), FilesError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.browser.pane_of(&owner, side) {
            pane.loading = true;
        }
        let work = cx.background_spawn(async move { work(&files, &path) });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                // The others are read again when their tab is shown.
                if hub.browser.owner == owner {
                    hub.reload_pane(side, cx);
                }
                if let Some(pane) = hub.browser.pane_of(&owner, side) {
                    pane.error = result.err().map(|e| text::files_error(&e));
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The selected files, or only `entry` if it is not one of them.
    fn picked(&self, side: usize, entry: Option<&FileEntry>) -> Option<Picked> {
        let pane = &self.browser.panes[side];
        let mut entries = pane.chosen();
        if let Some(entry) = entry.filter(|e| !entries.contains(e)) {
            entries = vec![entry.clone()];
        }
        // The drives of this PC are not files.
        let usable = !entries.is_empty() && !pane.path.is_empty();
        let entries = entries.into_iter().map(|e| (pane.path.clone(), e)).collect();
        pane.files.clone().filter(|_| usable).map(|from| Picked { from, entries })
    }

    /// Copies into the directory of a pane, or into the directory `name` in it.
    fn receive(&mut self, mut picked: Picked, side: usize, name: Option<&str>, cx: &mut Context<Self>) {
        let pane = &self.browser.panes[side];
        let Some(to) = pane.files.clone().filter(|_| !pane.path.is_empty()) else { return };
        let into = name.map_or(pane.path.clone(), |name| to.join(&pane.path, name));
        if Arc::ptr_eq(&picked.from, &to) || (picked.from.is_local() && to.is_local()) {
            // Where it already is, or into itself: the mouse has only slipped.
            picked.entries.retain(|(dir, e)| *dir != into && picked.from.join(dir, &e.name) != into);
        }
        if picked.entries.is_empty() {
            return;
        }
        let job = Job { picked, to, into, system: pane.name.clone(), id: pane.id.clone(), replace: false };
        if self.is_production(job.id.as_deref()) {
            self.browser.ask = Some(Ask::Copy(job));
            return cx.notify();
        }
        self.transfer(job, cx).detach();
    }

    /// Files of this PC, from another program.
    fn receive_paths(&mut self, paths: &ExternalPaths, side: usize, name: Option<&str>, cx: &mut Context<Self>) {
        self.receive(Picked { from: Arc::new(Files::local()), entries: pick(paths.paths()) }, side, name, cx);
    }

    fn dropped(&mut self, paths: &ExternalPaths, side: usize, name: Option<&str>, cx: &mut Context<Self>) {
        match self.browser.dragged.take() {
            Some(picked) => self.receive(picked, side, name, cx),
            None => self.receive_paths(paths, side, name, cx),
        }
    }

    /// A row that never left the window.
    fn dropped_row(&mut self, row: &DraggedRow, side: usize, name: Option<&str>, cx: &mut Context<Self>) {
        let entry = self.browser.panes[row.side].entries.get(row.index);
        if let Some(picked) = entry.and_then(|e| self.picked(row.side, Some(e))) {
            self.receive(picked, side, name, cx);
        }
    }

    fn paste(&mut self, side: usize, cx: &mut Context<Self>) {
        let number = exchange::clipboard_number();
        if let Some((picked, _)) = self.browser.copied.clone().filter(|(_, n)| *n == number) {
            return self.receive(picked, side, None, cx);
        }
        let entries = cx.read_from_clipboard().map(|item| item.into_entries()).into_iter().flatten();
        let paths =
            entries.filter_map(|e| if let ClipboardEntry::ExternalPaths(paths) = e { Some(paths) } else { None });
        match paths.last() {
            Some(paths) => self.receive_paths(&paths, side, None, cx),
            None => {
                self.browser.panes[side].error = Some(tr!("There are no files on the clipboard."));
                cx.notify();
            }
        }
    }

    fn copy_out(&mut self, side: usize, cx: &mut Context<Self>) {
        let Some(picked) = self.picked(side, None) else { return };
        let offer = self.offer(&picked, cx);
        // Windows calls the window back: nothing can be borrowed here.
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            #[cfg(windows)]
            let result = exchange::copy(offer);
            #[cfg(not(windows))]
            let result = match offer {
                Offer::Paths(paths) => exchange::copy(&paths),
                Offer::Remote(..) => match Self::stage(&hub, picked.clone(), cx).await {
                    Some(staged) => exchange::copy_staged(staged),
                    // The row of the transfer says why.
                    None => return,
                },
            };
            let _ = hub.update(cx, |hub, cx| {
                match result {
                    Ok(number) => hub.browser.copied = Some((picked, number)),
                    Err(error) => hub.browser.panes[side].error = Some(error.message().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn drag_out(&mut self, row: &DraggedRow, cx: &mut Context<Self>) {
        let side = row.side;
        let entry = self.browser.panes[side].entries.get(row.index);
        let Some(picked) = entry.and_then(|e| self.picked(side, Some(e))) else { return };
        let offer = self.offer(&picked, cx);
        self.browser.dragged = Some(picked);
        // As in `copy_out`. It ends when the button is released.
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = exchange::drag(offer);
            let _ = hub.update(cx, |hub, cx| {
                hub.browser.dragged = None;
                if let Err(error) = result {
                    hub.browser.panes[side].error = Some(error.message().into());
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What another program receives. It asks for the files from a thread of its own.
    fn offer(&self, picked: &Picked, cx: &mut Context<Self>) -> Offer {
        if picked.from.is_local() {
            return Offer::Paths(picked.entries.iter().map(|(dir, e)| PathBuf::from(dir).join(&e.name)).collect());
        }
        let names = picked.entries.iter().map(|(_, e)| (e.name.clone(), e.kind == FileKind::Dir)).collect();
        let (ask, asked) = async_channel::unbounded::<mpsc::Sender<Staged>>();
        let picked = picked.clone();
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Ok(answer) = asked.recv().await {
                // Without an answer the program knows that there is nothing.
                if let Some(staged) = Self::stage(&hub, picked.clone(), cx).await {
                    let _ = answer.send(staged);
                }
            }
        })
        .detach();
        Offer::Remote(
            names,
            Box::new(move || {
                let (answer, answered) = mpsc::channel();
                ask.send_blocking(answer).ok()?;
                answered.recv().ok()
            }),
        )
    }

    /// Copies the files into a temporary directory of this PC.
    async fn stage(hub: &WeakEntity<Self>, picked: Picked, cx: &mut AsyncApp) -> Option<Staged> {
        let dir = staging::staging_dir();
        let copied = hub.update(cx, |hub, cx| {
            let dir = dir.map_err(|source| FilesError::Local { path: String::new(), source })?;
            let (to, into) = (Arc::new(Files::local()), dir.path().to_string_lossy().into_owned());
            let job = Job { picked, to, into, system: tr!("another program"), id: None, replace: false };
            Ok((dir, hub.transfer(job, cx)))
        });
        let staged = match copied.ok()? {
            // The row of the transfer says why.
            Ok((dir, all)) => all.await.then(|| Staged::new(dir))?,
            Err(error) => Err(error),
        };
        let failed = |error: FilesError| {
            let _ = hub.update(cx, |hub, cx| {
                hub.browser.count += 1;
                let (id, outcome) = (hub.browser.count, Some(text::files_error(&error)));
                let label = tr!("Copy to %{system}", system = tr!("another program"));
                hub.browser.transfers.push(Transfer { id, label, progress: Arc::default(), outcome });
                cx.notify();
            });
        };
        staged.map_err(failed).ok()
    }

    /// Copies one thing at a time. The files that already exist wait for an answer.
    /// Gives whether everything was copied.
    fn transfer(&mut self, job: Job, cx: &mut Context<Self>) -> Task<bool> {
        let steps: Vec<_> = job
            .picked
            .entries
            .iter()
            .map(|(dir, entry)| {
                let label = tr!("%{name} to %{system}", name = entry.name, system = job.system);
                let progress = Arc::new(Progress::default());
                self.browser.count += 1;
                let id = self.browser.count;
                self.browser.transfers.push(Transfer { id, label, progress: progress.clone(), outcome: None });
                (id, dir.clone(), entry.clone(), progress)
            })
            .collect();
        let copying = cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let (mut existing, mut all) = (Vec::new(), true);
            for (id, dir, entry, progress) in steps {
                let (job, from, copied) = (job.clone(), dir.clone(), entry.clone());
                let result = cx.background_spawn(async move { copy_entry(&job, &from, &copied, &progress) }).await;
                all &= result.is_ok();
                let _ = hub.update(cx, |hub, cx| {
                    let transfers = &mut hub.browser.transfers;
                    let outcome = match result {
                        Ok(skipped) if skipped.is_empty() => None,
                        Ok(skipped) => Some(tr!("Left out: %{names}", names = skipped.join(", "))),
                        Err(FilesError::Cancelled) => None,
                        Err(FilesError::Exists) if entry.kind == FileKind::File => {
                            existing.push((dir, entry));
                            None
                        }
                        Err(error) => Some(text::files_error(&error)),
                    };
                    match outcome {
                        None => transfers.retain(|t| t.id != id),
                        some => transfers.iter_mut().filter(|t| t.id == id).for_each(|t| t.outcome = some.clone()),
                    }
                    cx.notify();
                });
            }
            let _ = hub.update(cx, |hub, cx| {
                for side in 0..2 {
                    let pane = &hub.browser.panes[side];
                    if pane.path == job.into && pane.files.as_ref().is_some_and(|f| Arc::ptr_eq(f, &job.to)) {
                        hub.reload_pane(side, cx);
                    }
                }
                if !existing.is_empty() {
                    hub.browser.ask = Some(Ask::Copy(Job {
                        picked: Picked { entries: existing, ..job.picked },
                        replace: true,
                        ..job
                    }));
                }
                cx.notify();
            });
            all
        });
        self.tick(cx);
        cx.notify();
        copying
    }

    /// Shows the progress as long as something is moving.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.browser.ticking, true) {
            return;
        }
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(TICK).await;
                let going = hub.update(cx, |hub, cx| {
                    cx.notify();
                    hub.browser.ticking = hub.browser.transfers.iter().any(|t| t.outcome.is_none());
                    hub.browser.ticking
                });
                if !going.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn edit(&mut self, side: usize, files: Arc<Files>, path: String, cx: &mut Context<Self>) {
        let editor = self.editor();
        let pane = &mut self.browser.panes[side];
        if files.is_local() {
            let started = std::process::Command::new(editor).arg(&path).spawn();
            pane.error = started.err().map(|e| e.to_string().into());
            return cx.notify();
        }
        // The same file twice would be a conflict with itself.
        let open = |e: &&Editing| Arc::ptr_eq(&e.files, &files) && e.edit.path == path;
        if let Some(known) = self.browser.edits.iter().find(open) {
            pane.error = known.edit.open(&editor).err().map(|e| text::files_error(&e));
            return cx.notify();
        }
        pane.loading = true;
        let label = tr!("%{name} on %{system}", name = path, system = pane.name);
        let (system, owner) = (pane.id.clone(), self.browser.owner.clone());
        let work = cx.background_spawn({
            let files = files.clone();
            async move {
                let edit = Edit::start(&files, &path)?;
                edit.open(&editor).map(|()| edit)
            }
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                if let Some(pane) = hub.browser.pane_of(&owner, side) {
                    pane.loading = false;
                    pane.error = result.as_ref().err().map(text::files_error);
                }
                if let Ok(edit) = result {
                    hub.browser.count += 1;
                    hub.browser.edits.push(Editing {
                        id: hub.browser.count,
                        label,
                        files,
                        system,
                        edit,
                        seen: None,
                        declined: None,
                        sending: false,
                        outcome: None,
                    });
                    if hub.browser.edits.len() == 1 {
                        hub.watch(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Sends the files that the user saves, until none is open.
    fn watch(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(WATCH).await;
                let going = hub.update(cx, |hub, cx| {
                    let mut ready = Vec::new();
                    for editing in hub.browser.edits.iter_mut().filter(|e| !e.sending) {
                        let present = editing.edit.changed();
                        // The same version twice: the editor has finished.
                        if present.is_some() && present == editing.seen && present != editing.declined {
                            ready.extend(present.clone().map(|version| (editing.id, version, editing.system.clone())));
                        }
                        editing.seen = present;
                    }
                    for (edit, version, system) in ready {
                        if !hub.is_production(system.as_deref()) {
                            hub.send(edit, false, cx);
                        } else if hub.browser.ask.is_none() {
                            hub.browser.ask = Some(Ask::Send { edit, version, conflict: false });
                            cx.notify();
                        }
                    }
                    !hub.browser.edits.is_empty()
                });
                if !going.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn send(&mut self, id: usize, force: bool, cx: &mut Context<Self>) {
        let Some(editing) = self.browser.edits.iter_mut().find(|e| e.id == id) else { return };
        (editing.sending, editing.outcome) = (true, None);
        let (edit, files, version) = (editing.edit.clone(), editing.files.clone(), editing.edit.changed());
        let work = cx.background_spawn(async move { edit.send(&files, force) });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                let Some(editing) = hub.browser.edits.iter_mut().find(|e| e.id == id) else { return };
                editing.sending = false;
                match result {
                    Ok(edit) => (editing.edit, editing.outcome) = (edit, Some(tr!("Saved"))),
                    Err(error) => {
                        editing.outcome = Some(text::files_error(&error));
                        // Not again until the user saves, or answers.
                        editing.declined.clone_from(&version);
                        if let (FilesError::Changed | FilesError::Exists, Some(version)) = (error, version) {
                            hub.browser.ask = Some(Ask::Send { edit: id, version, conflict: true });
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The editor chosen in the settings, or the best one of this PC.
    fn editor(&self) -> PathBuf {
        let mut known = editors();
        let chosen = known.iter().position(|(name, _)| Some(*name) == self.settings.editor.as_deref());
        if known.is_empty() { "notepad.exe".into() } else { known.swap_remove(chosen.unwrap_or(0)).1 }
    }

    pub fn files_page(&mut self, colors: Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let (Some(side), Some(focus)) = (self.browser.refocus.take(), &self.browser.focus) {
            window.focus(&focus[side], cx);
        }
        let panes = [0, 1].map(|side| self.pane(side, colors, cx));
        let mut page = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .px(px(24.0))
            .pb(px(16.0))
            .child(div().flex_1().min_h(px(0.0)).flex().gap(px(12.0)).children(panes));
        let running = self.browser.transfers.len() + self.browser.edits.len();
        if running > 0 {
            let mut rows: Vec<AnyElement> =
                self.browser.transfers.iter().map(|t| transfer_row(t, colors, cx)).collect();
            rows.extend(self.browser.edits.iter().map(|e| editing_row(e, colors, cx)));
            let list = div().flex().flex_col().gap(px(4.0)).children(rows);
            let height = (44.0 * running as f32).min(180.0);
            page = page
                .child(div().flex_none().h(px(height)).child(ScrollViewer::new("transfers").size_full().child(list)));
        }
        page.into_any_element()
    }

    fn pane(&self, side: usize, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pane = &self.browser.panes[side];
        let mut out = div()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(colors.stroke)
            .bg(colors.card)
            .child(self.system_row(side, colors, cx))
            .child(self.path_row(side, cx));
        if let Some(error) = &pane.error {
            let hub = cx.entity();
            out = out.child(
                InfoBar::new(("files-error", side))
                    .severity(InfoBarSeverity::Error)
                    .message(error.clone())
                    .open(true)
                    .on_close(move |_, cx| {
                        hub.update(cx, |hub, cx| {
                            hub.browser.panes[side].error = None;
                            cx.notify();
                        })
                    }),
            );
        }
        if pane.truncated {
            let text = tr!("There are more files, which are not shown.");
            out = out.child(div().text_size(px(12.0)).text_color(colors.secondary).child(text));
        }
        out.child(self.entry_list(side, colors, cx)).child(self.commands(side, cx))
    }

    fn system_row(&self, side: usize, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pane = &self.browser.panes[side];
        let query = pane.query.clone().unwrap_or_default().to_lowercase();
        let mut known: Vec<&Item> =
            self.items().iter().filter(|i| i.files && i.name.to_lowercase().contains(&query)).collect();
        known.sort_by_key(|i| std::cmp::Reverse(i.last_used));
        let this_pc = tr!("This PC").to_lowercase().contains(&query).then_some(None);
        let known: Vec<Option<Item>> =
            this_pc.into_iter().chain(known.into_iter().cloned().map(Some)).take(SUGGESTIONS).collect();
        let labels = known.iter().map(|i| match i {
            None => tr!("This PC"),
            Some(item) if item.group.is_empty() => item.name.clone().into(),
            Some(item) => format!("{} · {}", item.name, item.group).into(),
        });
        let labels: Vec<SharedString> = labels.collect();
        let (typing, choosing) = (cx.entity(), cx.entity());
        let system = AutoSuggestBox::new(("system", side))
            .text(pane.query.clone().unwrap_or_else(|| pane.name.clone()))
            .accessibility_label(tr!("System"))
            .placeholder(tr!("Search connections"))
            .update_text_on_select(false)
            .suggestions(labels)
            .on_text_changed(move |text, reason, _, cx| {
                if reason == gpui_winui::TextChangeReason::UserInput {
                    let text = text.clone();
                    typing.update(cx, |hub, cx| {
                        hub.browser.panes[side].query = Some(text);
                        cx.notify();
                    })
                }
            })
            .on_query_submitted(move |event, _, cx| {
                // Without a choice, the first one.
                if let Some(item) = known.get(event.chosen_suggestion.unwrap_or(0)) {
                    choosing.update(cx, |hub, cx| hub.enter_system(side, item.as_ref(), cx))
                }
            });
        let mut row = div().flex().items_center().gap(px(8.0)).child(div().flex_1().min_w(px(0.0)).child(system));
        if pane.loading {
            row = row.child(ProgressRing::new(("files-loading", side)).size(px(16.0)));
        }
        if self.is_production(pane.id.as_deref()) {
            row = row.child(production(colors));
        }
        // Without files, connecting as root may be what failed.
        if pane.root || pane.files.as_ref().is_some_and(|f| f.accepts_sudo()) {
            let hub = cx.entity();
            row = row.child(
                CheckBox::new(("root", side))
                    .content(tr!("As root"))
                    .accessibility_label(tr!("As root"))
                    .checked(pane.root)
                    .min_w(px(0.0))
                    .on_change(move |_, _, cx| {
                        hub.update(cx, |hub, cx| {
                            let pane = &mut hub.browser.panes[side];
                            (pane.root, pane.files) = (!pane.root, None);
                            let path = Some(pane.path.clone()).filter(|p| !p.is_empty());
                            hub.connect(side, path, cx);
                        })
                    }),
            );
        }
        row
    }

    fn path_row(&self, side: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pane = &self.browser.panes[side];
        let ready = pane.files.is_some() && !pane.loading;
        let top = pane.files.as_ref().is_none_or(|f| f.parent(&pane.path).is_none());
        let up = icon_button(["up-0", "up-1"][side], glyphs::UP, tr!("Up"))
            .disabled(!ready || top)
            .on_click(cx.listener(move |hub, _, _, cx| hub.go_up(side, cx)));
        let reload = icon_button(["reload-0", "reload-1"][side], glyphs::REFRESH, tr!("Reload"))
            .on_click(cx.listener(move |hub, _, _, cx| hub.reload_pane(side, cx)));
        let new = icon_button(["new-dir-0", "new-dir-1"][side], glyphs::NEW_FOLDER, tr!("New folder"))
            .disabled(!ready || pane.path.is_empty())
            .on_click(cx.listener(move |hub, _, _, cx| {
                hub.browser.ask = hub.directory(side).map(|place| Ask::Name { place, old: None, text: "".into() });
                cx.notify();
            }));
        let (typing, going) = (cx.entity(), cx.entity());
        let path = AutoSuggestBox::new(("path", side))
            .text(pane.typed.clone())
            .accessibility_label(tr!("Path"))
            .suggestions(pane.places.clone())
            .on_text_changed(move |text, _, _, cx| {
                let text = text.clone();
                typing.update(cx, |hub, cx| {
                    hub.browser.panes[side].typed = text;
                    cx.notify();
                })
            })
            .on_query_submitted(move |event, _, cx| {
                let path = event.query_text.to_string();
                going.update(cx, |hub, cx| hub.go(side, path, cx))
            });
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(up)
            .child(div().flex_1().min_w(px(0.0)).child(path))
            .child(reload)
            .child(new)
    }

    fn entry_list(&self, side: usize, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pane = &self.browser.panes[side];
        let (rows, labels) = (pane.entries.clone(), pane.entries.clone());
        let (row_hub, hub) = (cx.entity(), cx.entity());
        let zone = TimeZone::system();
        // The scroll position belongs to the directory.
        let id = SharedString::from(format!("entries/{side}/{}", pane.path));
        let list = ListView::new(id, rows.len(), move |index, _, _| {
            entry_row(side, index, &rows[index], colors, &zone, row_hub.clone())
        })
        .selection_mode(SelectionMode::Extended)
        .selected(pane.selected.clone())
        .item_label(move |index| labels[index].name.clone().into())
        .on_selection_changed(move |event, _, cx| {
            let selected = event.selected.clone();
            hub.update(cx, |hub, cx| {
                hub.browser.panes[side].selected = selected;
                cx.notify();
            })
        })
        .size_full();
        let over = colors.stroke;
        div()
            .flex_1()
            .min_h(px(0.0))
            .rounded(px(4.0))
            .when_some(self.browser.focus.as_ref(), |list, focus| list.track_focus(&focus[side]))
            // Windows drags in place of GPUI, so that other programs can take the files.
            .on_drag_move(cx.listener(move |hub, event: &DragMoveEvent<DraggedRow>, window, cx| {
                let row = event.drag(cx);
                // On macOS GPUI drags inside the window, and other programs only take over outside.
                let inside = Bounds::new(Point::default(), window.viewport_size()).contains(&event.event.position);
                if row.side == side && (cfg!(windows) || !inside) {
                    let row = DraggedRow { side, index: row.index };
                    cx.stop_active_drag(window);
                    hub.drag_out(&row, cx);
                }
            }))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(over))
            .on_drop(cx.listener(move |hub, paths: &ExternalPaths, _, cx| hub.dropped(paths, side, None, cx)))
            .drag_over::<DraggedRow>(move |style, _, _, _| style.bg(over))
            .on_drop(cx.listener(move |hub, row: &DraggedRow, _, cx| hub.dropped_row(row, side, None, cx)))
            .on_key_down(cx.listener(
                move |hub, event: &gpui::KeyDownEvent, _, cx| match event.keystroke.key.as_str() {
                    "c" if event.keystroke.modifiers.secondary(cx) => hub.copy_out(side, cx),
                    "v" if event.keystroke.modifiers.secondary(cx) => hub.paste(side, cx),
                    "enter" => {
                        if let [entry] = &hub.browser.panes[side].chosen()[..] {
                            hub.open_entry(side, entry, cx);
                        }
                    }
                    "backspace" => hub.go_up(side, cx),
                    _ => {}
                },
            ))
            .child(list)
    }

    fn commands(&self, side: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (pane, other) = (&self.browser.panes[side], &self.browser.panes[1 - side]);
        let chosen = pane.chosen();
        let ready = pane.files.is_some() && !pane.loading && !chosen.is_empty() && !pane.path.is_empty();
        let single = ready && chosen.len() == 1;
        let copies = ready && other.files.is_some() && !(other.path.is_empty() || other.loading);
        let is_file = chosen.first().is_some_and(|e| e.kind == FileKind::File);
        let is_bucket = pane.files.as_ref().is_some_and(|f| f.is_bucket());
        let copy = Button::new(("copy-files", side))
            .accent()
            .content(tr!("Copy to %{system}", system = other.name))
            .disabled(!copies)
            .on_click(cx.listener(move |hub, _, _, cx| {
                if let Some(picked) = hub.picked(side, None) {
                    hub.receive(picked, 1 - side, None, cx);
                }
            }));
        let clip = icon_button(
            ["clip-0", "clip-1"][side],
            glyphs::COPY,
            if cfg!(windows) { tr!("Copy (Ctrl+C)") } else { tr!("Copy (⌘C)") },
        )
        .disabled(!ready)
        .on_click(cx.listener(move |hub, _, _, cx| hub.copy_out(side, cx)));
        let paste = icon_button(
            ["paste-0", "paste-1"][side],
            glyphs::PASTE,
            if cfg!(windows) { tr!("Paste (Ctrl+V)") } else { tr!("Paste (⌘V)") },
        )
        .disabled(pane.files.is_none() || pane.loading || pane.path.is_empty())
        .on_click(cx.listener(move |hub, _, _, cx| hub.paste(side, cx)));
        let edit = Button::new(("edit-file", side)).content(tr!("Edit")).disabled(!single || !is_file).on_click(
            cx.listener(move |hub, _, _, cx| {
                if let [entry] = &hub.browser.panes[side].chosen()[..] {
                    hub.open_entry(side, entry, cx);
                }
            }),
        );
        let rename = Button::new(("rename-file", side)).content(tr!("Rename")).disabled(!single || is_bucket).on_click(
            cx.listener(move |hub, _, _, cx| {
                if let [entry] = &hub.browser.panes[side].chosen()[..] {
                    let (old, text) = (Some(entry.name.clone()), entry.name.clone().into());
                    hub.browser.ask = hub.directory(side).map(|place| Ask::Name { place, old, text });
                    cx.notify();
                }
            }),
        );
        // This PC has a bin, which Explorer uses.
        let last = if pane.id.is_none() {
            let path = pane.path.clone();
            Button::new(("explorer", side))
                .content(if cfg!(windows) { tr!("Open in Explorer") } else { tr!("Open in Finder") })
                .disabled(path.is_empty())
                .on_click(move |_, _, _| {
                    // It gives an error code even when it works.
                    let _ = std::process::Command::new(crate::BROWSER).arg(&path).spawn();
                })
        } else {
            Button::new(("delete-files", side)).content(tr!("Delete")).disabled(!ready).on_click(cx.listener(
                move |hub, _, _, cx| {
                    let entries = hub.browser.panes[side].chosen();
                    hub.browser.ask = hub.directory(side).map(|place| Ask::Delete { place, entries });
                    cx.notify();
                },
            ))
        };
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .gap(px(8.0))
            .child(copy)
            .child(clip)
            .child(paste)
            .children([edit, rename, last])
    }

    pub fn files_dialog(&self, cx: &mut Context<Self>) -> ContentDialog {
        let warning = |production: bool, text: SharedString| match production {
            true => format!("{} {text}", tr!("This is a production system.")).into(),
            false => text,
        };
        let names = |entries: &[FileEntry]| {
            let names: Vec<&str> = entries.iter().take(10).map(|e| e.name.as_str()).collect();
            let more = if entries.len() > names.len() { ", …" } else { "" };
            format!("{}{more}", names.join(", "))
        };
        let copied = |job: &Job| {
            let entries: Vec<FileEntry> = job.picked.entries.iter().map(|(_, e)| e.clone()).collect();
            names(&entries)
        };
        let (title, action, content): (SharedString, SharedString, AnyElement) = match &self.browser.ask {
            None => ("".into(), "".into(), div().into_any_element()),
            Some(Ask::Name { place, old, text }) => {
                let hub = cx.entity();
                let field = TextBox::new("file-name").header(tr!("Name")).text(text.clone()).on_text_changed(
                    move |new, _, cx| {
                        let new = new.clone();
                        hub.update(cx, |hub, cx| {
                            if let Some(Ask::Name { text, .. }) = &mut hub.browser.ask {
                                *text = new;
                            }
                            cx.notify();
                        })
                    },
                );
                let notice = self.is_production(place.id.as_deref()).then(|| tr!("This is a production system."));
                let content = div().flex().flex_col().gap(px(8.0)).children(notice).child(field).into_any_element();
                match old {
                    Some(old) => (tr!("Rename “%{name}”", name = old), tr!("Rename"), content),
                    None => (tr!("New folder"), tr!("Create"), content),
                }
            }
            Some(Ask::Delete { place, entries }) => {
                let text = tr!("%{names}. There is no bin: this cannot be undone.", names = names(entries));
                let title = tr!("Delete from %{system}?", system = place.system);
                (title, tr!("Delete"), warning(self.is_production(place.id.as_deref()), text).into_any_element())
            }
            Some(Ask::Copy(job)) if job.replace => {
                let text = tr!("%{names}. What they contain now will be lost.", names = copied(job));
                let title = tr!("Replace the files that already exist on %{system}?", system = job.system);
                (title, tr!("Replace"), warning(self.is_production(job.id.as_deref()), text).into_any_element())
            }
            Some(Ask::Copy(job)) => {
                let title = tr!("Copy to %{system}?", system = job.system);
                (title, tr!("Copy"), warning(true, copied(job).into()).into_any_element())
            }
            Some(Ask::Send { edit, conflict, .. }) => {
                let editing = self.browser.edits.iter().find(|e| e.id == *edit);
                let label = editing.map(|e| e.label.clone()).unwrap_or_default();
                let production = editing.is_some_and(|e| self.is_production(e.system.as_deref()));
                match conflict {
                    true => {
                        let text = tr!("Someone else has changed it since you opened it. Their changes will be lost.");
                        (
                            tr!("Replace %{name}?", name = label),
                            tr!("Replace"),
                            warning(production, text).into_any_element(),
                        )
                    }
                    false => {
                        let text = tr!("Your changes will replace the original.");
                        (tr!("Save %{name}?", name = label), tr!("Save"), warning(production, text).into_any_element())
                    }
                }
            }
        };
        let hub = cx.entity();
        ContentDialog::new("files-dialog")
            .open(self.browser.ask.is_some())
            .title(title)
            .content(content)
            .primary_button_text(action)
            .close_button_text(tr!("Cancel"))
            .default_button(match &self.browser.ask {
                Some(Ask::Name { .. }) => ContentDialogButton::Primary,
                _ => ContentDialogButton::Close,
            })
            .on_result(move |result, _, cx| {
                hub.update(cx, |hub, cx| {
                    if let Some(ask) = hub.browser.ask.take() {
                        hub.answer(ask, result == ContentDialogResult::Primary, cx);
                    }
                    cx.notify();
                })
            })
    }

    fn answer(&mut self, ask: Ask, yes: bool, cx: &mut Context<Self>) {
        match ask {
            Ask::Send { edit, .. } if yes => self.send(edit, matches!(ask, Ask::Send { conflict: true, .. }), cx),
            Ask::Send { edit, version, .. } => {
                let editing = self.browser.edits.iter_mut().find(|e| e.id == edit);
                editing.into_iter().for_each(|e| {
                    e.declined = Some(version.clone());
                    e.outcome = Some(tr!("Not sent"));
                });
            }
            _ if !yes => {}
            Ask::Copy(job) => self.transfer(job, cx).detach(),
            Ask::Name { place, old, text } => {
                let name = text.trim().to_string();
                if name.is_empty() || name.contains('/') || [".", ".."].contains(&name.as_str()) {
                    if let Some(pane) = self.browser.pane_of(&place.owner, place.side) {
                        pane.error = Some(tr!("This name is not valid."));
                    }
                    return;
                }
                let work = move |files: &Files, dir: &str| match old {
                    Some(old) if old == name => Ok(()),
                    Some(old) => files.rename(&files.join(dir, &old), &files.place(dir, &name)?),
                    None => files.make_dir(&files.place(dir, &name)?),
                };
                self.alter(place, work, cx)
            }
            Ask::Delete { place, entries } => {
                let work = move |files: &Files, dir: &str| {
                    entries.iter().try_for_each(|e| files.delete(&files.join(dir, &e.name), e.kind))
                };
                self.alter(place, work, cx)
            }
        }
    }
}

fn copy_entry(job: &Job, dir: &str, entry: &FileEntry, progress: &Progress) -> Result<Vec<String>, FilesError> {
    let from = &job.picked.from;
    match entry.kind {
        FileKind::Dir => copy_dir(from, dir, &entry.name, &job.to, &job.into, progress),
        FileKind::File => {
            let (path, to) = (from.join(dir, &entry.name), job.to.place(&job.into, &entry.name)?);
            let expected = if job.replace { Expected::Anything } else { Expected::Nothing };
            copy_file(from, &path, &job.to, &to, &expected, progress).map(|_| Vec::new())
        }
        FileKind::Special => Err(FilesError::Unsupported("copying a special file")),
    }
}

fn entry_row(
    side: usize,
    index: usize,
    entry: &FileEntry,
    colors: Colors,
    zone: &TimeZone,
    hub: gpui::Entity<Hub>,
) -> AnyElement {
    let glyph = match entry.kind {
        FileKind::Dir => glyphs::FOLDER,
        FileKind::File => glyphs::DOCUMENT,
        FileKind::Special => glyphs::LINK,
    };
    let small = |width: f32, text: String| {
        div().flex_none().w(px(width)).truncate().text_size(px(12.0)).text_color(colors.secondary).child(text)
    };
    let size = if entry.kind == FileKind::File {
        humansize::format_size(entry.size, humansize::WINDOWS)
    } else {
        String::new()
    };
    let time = entry.modified.and_then(|t| Timestamp::from_second(i64::try_from(t).ok()?).ok());
    let time =
        time.map(|t| t.to_zoned_datetime(zone.clone()).strftime("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
    let (opened, hub_over, into) = (entry.clone(), hub.clone(), entry.name.clone());
    let (hub_row, name) = (hub.clone(), entry.name.clone());
    let row = div()
        .id(("entry", index))
        .w_full()
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(FontIcon::new(glyph).font_size(16.0))
        // A name can contain line breaks.
        .child(div().flex_1().min_w(px(0.0)).truncate().child(entry.name.replace(char::is_control, "\u{FFFD}")))
        .child(small(64.0, entry.owner.clone()))
        .child(small(72.0, size))
        .child(small(112.0, time))
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            if event.click_count == 2 {
                hub.update(cx, |hub, cx| hub.open_entry(side, &opened, cx));
            }
        })
        .on_drag(DraggedRow { side, index }, |_, _, _, cx| cx.new(|_| Empty));
    if entry.kind != FileKind::Dir {
        return row.into_any_element();
    }
    row.rounded(px(4.0))
        .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(colors.stroke))
        .on_drop(move |paths: &ExternalPaths, _, cx| {
            hub_over.update(cx, |hub, cx| hub.dropped(paths, side, Some(&into), cx))
        })
        .drag_over::<DraggedRow>(move |style, _, _, _| style.bg(colors.stroke))
        .on_drop(move |row: &DraggedRow, _, cx| {
            hub_row.update(cx, |hub, cx| hub.dropped_row(row, side, Some(&name), cx))
        })
        .into_any_element()
}

fn status_row(label: SharedString, colors: Colors) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .h(px(40.0))
        .px(px(12.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(colors.stroke)
        .bg(colors.card)
        .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
}

fn transfer_row(transfer: &Transfer, colors: Colors, cx: &mut Context<Hub>) -> AnyElement {
    let (id, progress) = (transfer.id, transfer.progress.clone());
    let row = status_row(transfer.label.clone(), colors);
    if let Some(outcome) = &transfer.outcome {
        let close =
            Button::new(("close-transfer", id)).content(tr!("Close")).on_click(cx.listener(move |hub, _, _, cx| {
                hub.browser.transfers.retain(|t| t.id != id);
                cx.notify();
            }));
        let outcome = div().flex_1().min_w(px(0.0)).truncate().text_color(colors.secondary).child(outcome.clone());
        return row.child(outcome).child(close).into_any_element();
    }
    let (done, total) = (progress.done(), progress.total());
    let size = |n| humansize::format_size(n, humansize::WINDOWS);
    let amount = if total == 0 { size(done) } else { format!("{} / {}", size(done), size(total)) };
    let bar = ProgressBar::new(("progress", id))
        .range(0.0, total.max(1) as f64)
        .value(done as f64)
        .indeterminate(total == 0)
        .accessibility_label(transfer.label.clone());
    let cancel = Button::new(("cancel-transfer", id)).content(tr!("Cancel")).on_click(move |_, _, cx| {
        let progress = progress.clone();
        // It waits for the programs to stop.
        cx.background_spawn(async move { progress.cancel() }).detach();
    });
    row.child(div().w(px(200.0)).child(bar))
        .child(div().w(px(140.0)).text_size(px(12.0)).text_color(colors.secondary).child(amount))
        .child(cancel)
        .into_any_element()
}

fn editing_row(editing: &Editing, colors: Colors, cx: &mut Context<Hub>) -> AnyElement {
    let id = editing.id;
    let state = match &editing.outcome {
        _ if editing.sending => tr!("Saving"),
        Some(outcome) => outcome.clone(),
        None => tr!("Open in the editor"),
    };
    // What was not sent would be lost with the copy.
    let unsent = editing.edit.changed().is_some();
    let stop = Button::new(("stop-editing", id))
        .content(if unsent { tr!("Send") } else { tr!("Stop editing") })
        .disabled(editing.sending)
        .on_click(cx.listener(move |hub, _, _, cx| {
            if unsent {
                return hub.send(id, false, cx);
            }
            if let Some(at) = hub.browser.edits.iter().position(|e| e.id == id) {
                hub.browser.edits.remove(at).edit.end();
            }
            cx.notify();
        }));
    let discard = unsent.then(|| {
        Button::new(("discard-edit", id)).content(tr!("Discard")).disabled(editing.sending).on_click(cx.listener(
            move |hub, _, _, cx| {
                if let Some(at) = hub.browser.edits.iter().position(|e| e.id == id) {
                    hub.browser.edits.remove(at).edit.end();
                }
                cx.notify();
            },
        ))
    });
    status_row(editing.label.clone(), colors)
        .child(FontIcon::new(glyphs::EDIT).font_size(14.0))
        .child(div().max_w(px(360.0)).truncate().text_color(colors.secondary).child(state))
        .children(discard)
        .child(stop)
        .into_any_element()
}
