//! Two panes with the files of any two systems, and the copies between them.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use gpui::{AppContext, AsyncApp, Context, SharedString, WeakEntity};
use shellgate_core::{Edit, FileEntry, FileKind, Files, FilesError, Item, Progress, Start};

use crate::{hub::Hub, text, ui::Order};

mod edit;
mod transfer;
mod view;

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
    /// The list that takes the focus: the file that had it is no longer there.
    refocus: Option<usize>,
}

/// Files of one system, each with its directory.
#[derive(Clone)]
struct Picked {
    from: Arc<Files>,
    entries: Vec<(String, FileEntry)>,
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
    order: Order,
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
            order: Order::default(),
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
    /// Shows these files in the order that the user chose, with those of `kept` selected.
    fn arrange(&mut self, mut entries: Vec<FileEntry>, kept: &[FileEntry]) {
        self.order.sort(&mut entries);
        // By name: the positions are of other files now.
        let is_kept = |e: &FileEntry| kept.iter().any(|k| k.name == e.name);
        self.selected = entries.iter().enumerate().filter(|(_, e)| is_kept(e)).map(|(i, _)| i).collect();
        self.entries = Rc::new(entries);
    }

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
        let Pane { serial, order, .. } = self.browser.panes[side];
        self.browser.panes[side] = Pane { serial, order, ..Pane::default() };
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
                        let kept = if pane.path == path { pane.chosen() } else { Vec::new() };
                        pane.arrange(listing.entries, &kept);
                        pane.truncated = listing.truncated;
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
}
