//! Two panes with the files of any two systems.

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::{Margin, Rect},
    style::Stylize,
};
use shellgate_core::{
    Edit, Expected, FileEntry, FileKind, Files, FilesError, Item, Listing, Progress, copy_dir, copy_file, editors,
};

use super::{
    App, Page,
    dialog::{Field, Row},
    ui::{
        ACCENT, BAD, CARD, Command, Cursor, DIM, FAINT, Flow, HOVER, Hit, LAYER, SELECTED, TEXT, Ui, WARN, act,
        movement,
    },
};

/// How often to look whether an editor has saved.
const WATCH: Duration = Duration::from_secs(1);
/// Below this width only the pane in use is shown.
const WIDE: u16 = 80;

#[derive(Default)]
pub struct Browser {
    panes: [Pane; 2],
    side: usize,
    transfers: Vec<Transfer>,
    edits: Vec<Editing>,
    looked: Option<Instant>,
}

#[derive(Default)]
struct Pane {
    /// `None` is this PC.
    system: Option<Item>,
    as_root: bool,
    files: Option<Arc<Files>>,
    path: String,
    entries: Vec<FileEntry>,
    truncated: bool,
    /// Network file systems, such as EFS.
    mounts: Vec<String>,
    cursor: Cursor,
    marked: BTreeSet<String>,
    /// Changes at every reading, so that late answers are ignored.
    turn: usize,
    is_loading: bool,
    error: Option<String>,
}

struct Transfer {
    id: usize,
    label: String,
    progress: Arc<Progress>,
}

/// A file of another system that an editor has open.
struct Editing {
    id: usize,
    label: String,
    files: Arc<Files>,
    production: bool,
    edit: Edit,
    /// The version found by the last look.
    seen: Option<String>,
    /// A version that the user does not want to send, or that could not be.
    declined: Option<String>,
    is_sending: bool,
    outcome: String,
}

/// What a copy could not do.
#[derive(Default)]
struct Left {
    existing: Vec<(String, FileKind)>,
    errors: Vec<String>,
}

impl Pane {
    fn name(&self) -> String {
        self.system.as_ref().map_or("This PC".into(), |i| i.name.clone())
    }

    fn is_production(&self) -> bool {
        self.system.as_ref().is_some_and(|i| i.production)
    }

    fn parent(&self) -> Option<String> {
        self.files.as_ref()?.parent(&self.path)
    }

    /// The first line goes up, when there is somewhere to go.
    fn shift(&self) -> usize {
        usize::from(self.parent().is_some())
    }

    fn count(&self) -> usize {
        self.entries.len() + self.shift()
    }

    fn entry(&self) -> Option<&FileEntry> {
        self.entries.get(self.cursor.at.checked_sub(self.shift())?)
    }

    /// The marked entries, or the one under the cursor.
    fn picked(&self) -> Vec<(String, FileKind)> {
        let marked = self.entries.iter().filter(|e| self.marked.contains(&e.name));
        let picked: Vec<_> = marked.map(|e| (e.name.clone(), e.kind)).collect();
        if picked.is_empty() { self.entry().map(|e| (e.name.clone(), e.kind)).into_iter().collect() } else { picked }
    }
}

impl Browser {
    /// What would be lost by closing now.
    pub fn unfinished(&self) -> Vec<String> {
        let copies = self.transfers.iter().map(|t| format!("Not finished: {}.", t.label));
        let edits = self.edits.iter().filter(|e| e.edit.changed().is_some());
        copies.chain(edits.map(|e| format!("Not sent: {}.", e.label))).collect()
    }

    pub fn close(&mut self) {
        self.transfers.iter().for_each(|t| t.progress.cancel());
        self.edits.drain(..).for_each(|e| e.edit.end());
    }
}

fn quantity(names: &[(String, FileKind)]) -> String {
    match names {
        [(name, _)] => name.clone(),
        _ => format!("{} items", names.len()),
    }
}

pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (bytes as f64, 0);
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        (value, unit) = (value / 1024.0, unit + 1);
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {}", UNITS[unit]) }
}

impl App {
    /// Shows the files of a connection next to those of this PC.
    pub fn browse_item(&mut self, item: &Item) {
        self.page = Page::Files;
        self.files.side = 1;
        self.connect(1, Some(item.clone()), false);
        self.show_files();
    }

    pub fn show_files(&mut self) {
        for side in [0, 1] {
            let pane = &self.files.panes[side];
            if pane.files.is_none() && !pane.is_loading {
                self.connect(side, pane.system.clone(), false);
            }
        }
    }

    fn connect(&mut self, side: usize, system: Option<Item>, as_root: bool) {
        let Some(catalog) = self.catalog.clone() else { return };
        let id = system.as_ref().map(|i| i.id.clone());
        let turn = self.files.panes[side].turn + 1;
        self.files.panes[side] = Pane { system, as_root, turn, is_loading: true, ..Default::default() };
        let work = move || {
            let files = match id {
                None => Files::local(),
                Some(id) => Files::open(catalog, &id, as_root)?,
            };
            let start = files.start()?;
            let listing = files.list(&start.home)?;
            Ok::<_, FilesError>((files, start, listing))
        };
        let label = format!("Opening {}", self.files.panes[side].name());
        self.work(label, work, move |app, result| {
            let pane = &mut app.files.panes[side];
            if pane.turn != turn {
                return;
            }
            pane.is_loading = false;
            match result {
                Ok((files, start, listing)) => {
                    (pane.files, pane.mounts) = (Some(Arc::new(files)), start.mounts);
                    pane.show(start.home, listing, None);
                }
                Err(error) => pane.error = Some(super::sentence(&error.to_string())),
            }
        });
    }

    /// Reads a folder. `name` is where the cursor goes.
    fn read_folder(&mut self, side: usize, path: String, name: Option<String>) {
        let pane = &mut self.files.panes[side];
        let Some(files) = pane.files.clone() else { return };
        (pane.turn, pane.is_loading, pane.error) = (pane.turn + 1, true, None);
        let (turn, wanted) = (pane.turn, path.clone());
        self.work(
            "Reading the folder",
            move || files.list(&wanted),
            move |app, result| {
                let pane = &mut app.files.panes[side];
                if pane.turn != turn {
                    return;
                }
                pane.is_loading = false;
                match result {
                    Ok(listing) => pane.show(path, listing, name),
                    Err(error) => pane.error = Some(super::sentence(&error.to_string())),
                }
            },
        );
    }

    fn reload_pane(&mut self, side: usize) {
        let pane = &self.files.panes[side];
        if pane.files.is_none() {
            return self.connect(side, pane.system.clone(), pane.as_root);
        }
        let (path, name) = (pane.path.clone(), pane.entry().map(|e| e.name.clone()));
        self.read_folder(side, path, name);
    }

    fn go_up(&mut self, side: usize) {
        let pane = &self.files.panes[side];
        if let Some(parent) = pane.parent() {
            let name = pane.path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().map(String::from);
            self.read_folder(side, parent, name);
        }
    }

    fn enter_entry(&mut self) {
        let side = self.files.side;
        let pane = &self.files.panes[side];
        let Some(files) = &pane.files else { return };
        match pane.entry() {
            None => self.go_up(side),
            Some(entry) if entry.kind == FileKind::Dir => {
                let path = files.join(&pane.path, &entry.name);
                self.read_folder(side, path, None);
            }
            Some(_) => self.edit_file(),
        }
    }

    fn mark_entry(&mut self) {
        let pane = &mut self.files.panes[self.files.side];
        if let Some(name) = pane.entry().map(|e| e.name.clone())
            && !pane.marked.remove(&name)
        {
            pane.marked.insert(name);
        }
        pane.cursor.step(1, pane.count());
    }

    pub fn files_key(&mut self, key: KeyEvent) -> bool {
        let pane = &mut self.files.panes[self.files.side];
        if let Some(by) = movement(&key, 15) {
            pane.cursor.step(by, pane.count());
            return true;
        }
        match key.code {
            KeyCode::Tab | KeyCode::BackTab => self.files.side = 1 - self.files.side,
            KeyCode::Left => self.files.side = 0,
            KeyCode::Right => self.files.side = 1,
            _ => return false,
        }
        true
    }

    pub fn files_commands(&self) -> Vec<Command> {
        let pane = &self.files.panes[self.files.side];
        let mut commands = Vec::new();
        let mut add = |keys: &[&str], label: &str, run: fn(&mut App)| commands.push(Command::new(keys, label, run));
        add(&["s"], "System", |app| app.choose_system(app.files.side));
        if let Some(files) = &pane.files {
            add(&["Enter"], "Open", App::enter_entry);
            add(&["Bksp"], "Up", |app| app.go_up(app.files.side));
            if !pane.picked().is_empty() {
                add(&["Space", "Ins"], "Mark", App::mark_entry);
                add(&["c", "F5"], "Copy across", App::ask_copy);
                if pane.entry().is_some_and(|e| e.kind == FileKind::File) {
                    add(&["e", "F4"], "Edit", App::edit_file);
                }
                if !files.is_bucket() {
                    add(&["m", "F2"], "Rename", App::rename_entry);
                }
                if !files.is_local() {
                    add(&["Del", "F8"], "Delete", App::delete_entries);
                }
            }
            add(&["n", "F7"], "New folder", App::new_folder);
            add(&["g"], "Go to…", App::go_to);
            if files.accepts_sudo() {
                add(&["u"], if pane.as_root { "As user" } else { "As root" }, |app| {
                    let pane = &app.files.panes[app.files.side];
                    app.connect(app.files.side, pane.system.clone(), !pane.as_root);
                });
            }
        }
        add(&["r"], "Reload", |app| app.reload_pane(app.files.side));
        if !self.files.transfers.is_empty() {
            add(&["x"], "Stop the copy", |app| app.files.transfers.iter().for_each(|t| t.progress.cancel()));
        }
        commands
    }

    fn choose_system(&mut self, side: usize) {
        self.files.side = side;
        self.search_menu("Files of", move |app| {
            let present = app.files.panes[side].system.as_ref().map(|i| i.id.clone());
            let here = Row::new("This PC", "", move |app| app.connect(side, None, false)).chosen(present.is_none());
            let others = app.items.iter().filter(|i| i.files).map(|item| {
                let chosen = item.clone();
                Row::new(&item.name, &item.group, move |app| app.connect(side, Some(chosen.clone()), false))
                    .chosen(present.as_ref() == Some(&item.id))
            });
            std::iter::once(here).chain(others).collect()
        });
    }

    fn go_to(&mut self) {
        let side = self.files.side;
        let pane = &self.files.panes[side];
        let (path, mounts) = (pane.path.clone(), pane.mounts.clone());
        let ask = move |app: &mut App| {
            app.form("Go to", "Go", vec![Field::text("Folder", &path, "The whole path")], move |app, form| {
                let path = form.fields[0].value().trim().to_string();
                app.end_form(form.id, Ok(()));
                app.read_folder(side, path, None);
            });
        };
        if mounts.is_empty() {
            return ask(self);
        }
        let ask = std::rc::Rc::new(ask);
        self.menu("Go to", move |_| {
            let ask = ask.clone();
            let mounts = mounts.iter().map(|mount| {
                let path = mount.clone();
                Row::new(mount, "network file system", move |app| app.read_folder(side, path.clone(), None))
            });
            mounts.chain([Row::new("A folder…", "", move |app| ask(app))]).collect()
        });
    }

    /// Changes something in the present folder, then reads it again.
    fn alter(
        &mut self,
        label: &str,
        name: Option<String>,
        work: impl FnOnce(&Files, &str) -> Result<(), FilesError> + Send + 'static,
    ) {
        let side = self.files.side;
        let pane = &self.files.panes[side];
        let Some(files) = pane.files.clone() else { return };
        let path = pane.path.clone();
        self.work(
            label,
            move || work(&files, &path),
            move |app, result| {
                if let Err(error) = result {
                    app.fail(error);
                }
                let path = app.files.panes[side].path.clone();
                app.read_folder(side, path, name);
            },
        );
    }

    fn new_folder(&mut self) {
        self.form("New folder", "Create", vec![Field::text("Name", "", "")], |app, form| {
            let name = form.fields[0].value().trim().to_string();
            app.end_form(form.id, Ok(()));
            app.alter("Making the folder", Some(name.clone()), move |files, dir| {
                files.make_dir(&files.place(dir, &name)?)
            });
        });
    }

    fn rename_entry(&mut self) {
        let Some(old) = self.files.panes[self.files.side].entry().map(|e| e.name.clone()) else { return };
        self.form("Rename", "Rename", vec![Field::text("Name", &old, "")], move |app, form| {
            let (old, name) = (old.clone(), form.fields[0].value().trim().to_string());
            app.end_form(form.id, Ok(()));
            app.alter("Renaming", Some(name.clone()), move |files, dir| {
                files.rename(&files.join(dir, &old), &files.place(dir, &name)?)
            });
        });
    }

    fn delete_entries(&mut self) {
        let pane = &self.files.panes[self.files.side];
        let names = pane.picked();
        let production = if pane.is_production() { "This is a production system.\n" } else { "" };
        let list: Vec<&str> = names.iter().map(|(n, _)| n.as_str()).take(12).collect();
        let more = if names.len() > list.len() { "\n…" } else { "" };
        let text = format!(
            "{production}They are deleted from {} for good, with what the folders contain.\n\n{}{more}",
            pane.name(),
            list.join("\n")
        );
        self.ask(format!("Delete {}?", quantity(&names)), &text, "Delete", move |app| {
            let names = names.clone();
            app.alter("Deleting", None, move |files, dir| {
                names.iter().try_for_each(|(name, kind)| files.delete(&files.join(dir, name), *kind))
            });
        });
    }

    // Copies.

    fn ask_copy(&mut self) {
        let (from, to) = (&self.files.panes[self.files.side], &self.files.panes[1 - self.files.side]);
        let names = from.picked();
        if to.files.is_none() || names.is_empty() {
            return self.fail("the other pane has no folder to copy into");
        }
        if from.system.as_ref().map(|i| &i.id) == to.system.as_ref().map(|i| &i.id) && from.path == to.path {
            return self.fail("both panes show the same folder: choose another one on the other side");
        }
        let side = self.files.side;
        if !to.is_production() {
            return self.copy_entries(side, names, false);
        }
        let text = format!("This is a production system.\n\nThe copy goes in {}.", to.path);
        self.ask(format!("Copy {} to “{}”?", quantity(&names), to.name()), &text, "Copy", move |app| {
            app.copy_entries(side, names.clone(), false);
        });
    }

    fn copy_entries(&mut self, side: usize, names: Vec<(String, FileKind)>, replace: bool) {
        let (from, to) = (&self.files.panes[side], &self.files.panes[1 - side]);
        let (Some(source), Some(target)) = (from.files.clone(), to.files.clone()) else { return };
        let (dir, into) = (from.path.clone(), to.path.clone());
        let label = format!("{} to {}", quantity(&names), to.name());
        let progress = Arc::new(Progress::default());
        self.count += 1;
        let (id, shared, folder) = (self.count, progress.clone(), into.clone());
        self.files.transfers.push(Transfer { id, label: label.clone(), progress });
        let work = move || {
            let mut left = Left::default();
            for (name, kind) in names {
                let done = match kind {
                    FileKind::Dir => copy_dir(&source, &dir, &name, &target, &into, &shared).map(|skipped| {
                        left.errors.extend(skipped.into_iter().map(|s| format!("left out: {s}")));
                    }),
                    _ => target.place(&into, &name).and_then(|path| {
                        let expected = if replace { Expected::Anything } else { Expected::Nothing };
                        copy_file(&source, &source.join(&dir, &name), &target, &path, &expected, &shared).map(drop)
                    }),
                };
                match done {
                    Ok(()) => {}
                    Err(FilesError::Exists) => left.existing.push((name, kind)),
                    Err(FilesError::Cancelled) => {
                        left.errors.push("the copy was stopped".into());
                        break;
                    }
                    Err(error) => left.errors.push(format!("{name}: {error}")),
                }
            }
            left
        };
        self.work(format!("Copying {label}"), work, move |app, left| {
            app.files.transfers.retain(|t| t.id != id);
            app.files.panes[side].marked.clear();
            if app.files.panes[1 - side].path == folder {
                app.reload_pane(1 - side);
            }
            let Left { existing, mut errors } = left;
            let (dirs, files): (Vec<_>, Vec<_>) = existing.into_iter().partition(|(_, kind)| *kind == FileKind::Dir);
            errors.extend(dirs.into_iter().map(|(name, _)| format!("the folder {name} already exists there")));
            if !errors.is_empty() {
                app.fail(errors.join("\n"));
            } else if files.is_empty() {
                app.say(format!("Copied {label}"));
            }
            if !files.is_empty() {
                let list: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
                let text = format!("Already there:\n\n{}", list.join("\n"));
                let title = format!("Replace {}?", quantity(&files));
                app.ask(title, &text, "Replace", move |app| {
                    // The panes may show something else by now.
                    match app.files.panes[1 - side].path == folder {
                        true => app.copy_entries(side, files.clone(), true),
                        false => app.fail("the folder has changed in the meantime: copy again"),
                    }
                });
            }
        });
    }

    // Editors.

    fn editor(&self) -> Option<PathBuf> {
        let mut known = editors();
        let chosen = known.iter().position(|(name, _)| Some(*name) == self.settings.editor.as_deref()).unwrap_or(0);
        (chosen < known.len()).then(|| known.swap_remove(chosen).1)
    }

    fn edit_file(&mut self) {
        let pane = &self.files.panes[self.files.side];
        let (Some(files), Some(entry)) = (pane.files.clone(), pane.entry()) else { return };
        let Some(editor) = self.editor() else { return self.fail("this PC has no editor that Shellgate knows") };
        if entry.kind != FileKind::File {
            return self.fail("this is not a file that can be opened");
        }
        let path = files.join(&pane.path, &entry.name);
        if files.is_local() {
            if let Err(error) = std::process::Command::new(editor).arg(&path).spawn() {
                self.fail(error);
            }
            return;
        }
        // The same file twice would be a conflict with itself.
        if let Some(known) = self.files.edits.iter().find(|e| Arc::ptr_eq(&e.files, &files) && e.edit.path == path) {
            if let Err(error) = known.edit.open(&editor) {
                self.fail(error);
            }
            return;
        }
        let (label, production) = (format!("{path} on {}", pane.name()), pane.is_production());
        let source = files.clone();
        let work = move || {
            let edit = Edit::start(&source, &path)?;
            edit.open(&editor).map(|()| edit)
        };
        self.work("Opening the editor", work, move |app, result: Result<Edit, FilesError>| match result {
            Ok(edit) => {
                app.count += 1;
                app.files.edits.push(Editing {
                    id: app.count,
                    label,
                    files,
                    production,
                    edit,
                    seen: None,
                    declined: None,
                    is_sending: false,
                    outcome: "open: what you save goes there".into(),
                });
            }
            Err(error) => app.fail(error),
        });
    }

    /// Sends the files that the user saves.
    pub fn watch_edits(&mut self) {
        if self.files.edits.is_empty() || self.files.looked.is_some_and(|l| l.elapsed() < WATCH) {
            return;
        }
        self.files.looked = Some(Instant::now());
        let mut ready = Vec::new();
        for editing in self.files.edits.iter_mut().filter(|e| !e.is_sending) {
            let present = editing.edit.changed();
            // The same version twice: the editor has finished.
            if present.is_some() && present == editing.seen && present != editing.declined {
                ready.push((editing.id, editing.production, editing.label.clone(), present.clone()));
            }
            editing.seen = present;
        }
        for (id, production, label, version) in ready {
            if !production {
                self.send_edit(id, false);
            } else if self.dialogs.is_empty() {
                self.decline(id, version);
                let text = "This is a production system. The file there is replaced by the one you saved.";
                self.ask(format!("Send {label}?"), text, "Send", move |app| app.send_edit(id, false));
            }
        }
    }

    /// Does not ask again until the user saves.
    fn decline(&mut self, id: usize, version: Option<String>) {
        if let Some(editing) = self.files.edits.iter_mut().find(|e| e.id == id) {
            (editing.declined, editing.outcome) = (version, "saved here, not sent".into());
        }
    }

    fn send_edit(&mut self, id: usize, force: bool) {
        let Some(editing) = self.files.edits.iter_mut().find(|e| e.id == id) else { return };
        (editing.is_sending, editing.outcome) = (true, "sending".into());
        let (edit, files, version) = (editing.edit.clone(), editing.files.clone(), editing.edit.changed());
        let label = editing.label.clone();
        self.work(
            "Sending the file",
            move || edit.send(&files, force),
            move |app, result| {
                let Some(editing) = app.files.edits.iter_mut().find(|e| e.id == id) else { return };
                editing.is_sending = false;
                match result {
                    Ok(edit) => (editing.edit, editing.outcome) = (edit, "sent".into()),
                    Err(error) => {
                        app.decline(id, version);
                        if matches!(error, FilesError::Changed | FilesError::Exists) {
                            let text = "Someone else has changed it since you opened it. Their changes would be lost.";
                            app.ask(format!("Replace {label}?"), text, "Replace", move |app| app.send_edit(id, true));
                        } else {
                            app.fail(format!("{label}: {error}"));
                        }
                    }
                }
            },
        );
    }

    fn end_edit(&mut self, id: usize) {
        let Some(at) = self.files.edits.iter().position(|e| e.id == id) else { return };
        if self.files.edits[at].edit.changed().is_none() {
            return self.files.edits.remove(at).edit.end();
        }
        let text = "What you saved has not been sent, and would be lost.";
        self.ask(format!("Close {}?", self.files.edits[at].label), text, "Close", move |app| {
            if let Some(at) = app.files.edits.iter().position(|e| e.id == id) {
                app.files.edits.remove(at).edit.end();
            }
        });
    }

    // Drawing.

    pub fn draw_files(&self, ui: &mut Ui, area: Rect) {
        let below = (self.files.transfers.len() + self.files.edits.len()) as u16;
        let panes = Rect { height: area.height.saturating_sub(if below > 0 { below + 1 } else { 0 }), ..area };
        if area.width >= WIDE {
            let half = (panes.width - 1) / 2;
            self.draw_pane(0, ui, Rect { width: half, ..panes });
            self.draw_pane(1, ui, Rect { x: panes.x + half + 1, width: panes.width - half - 1, ..panes });
        } else {
            self.draw_pane(self.files.side, ui, panes);
        }
        let mut y = panes.bottom() + 1;
        for transfer in &self.files.transfers {
            let (done, total) = (transfer.progress.done(), transfer.progress.total());
            let place = Rect { y, height: 1, ..area };
            let amount = match total {
                0 => size(done),
                _ => format!("{} of {}  {}%", size(done), size(total), done.min(total) * 100 / total),
            };
            let progress = transfer.progress.clone();
            let stop = Command::new(&["x"], "Stop", move |_| progress.cancel());
            let width = super::ui::button_width(&stop);
            let text = vec![
                format!("{} ", ui.spinner()).fg(ACCENT),
                transfer.label.clone().fg(TEXT),
                format!("  {amount}").fg(DIM),
            ];
            let line = Rect { width: place.width.saturating_sub(width + 1), ..place };
            ui.put(line, text);
            // The line itself fills up.
            let filled = (u64::from(line.width) * done.min(total)).checked_div(total).unwrap_or(0) as u16;
            ui.fill(Rect { width: filled, ..line }, SELECTED);
            ui.button(line.right() + 1, y, &stop, false);
            y += 1;
        }
        for editing in &self.files.edits {
            let id = editing.id;
            let close = Command { keys: Vec::new(), label: "Close".into(), run: act(move |app| app.end_edit(id)) };
            let width = super::ui::button_width(&close);
            let line = Rect { y, height: 1, width: area.width.saturating_sub(width + 1), ..area };
            let text = vec!["✎ ".fg(ACCENT), editing.label.clone().fg(TEXT), format!("  {}", editing.outcome).fg(DIM)];
            ui.put(line, text);
            ui.button(line.right() + 1, y, &close, false);
            y += 1;
        }
    }

    fn draw_pane(&self, side: usize, ui: &mut Ui, area: Rect) {
        let pane = &self.files.panes[side];
        let is_here = side == self.files.side;
        ui.fill(area, LAYER);
        let head = Rect { height: 1, ..area };
        ui.fill(head, if is_here { SELECTED } else { CARD });
        let mut title = vec![format!(" {} ▾", pane.name()).fg(TEXT).bold()];
        if pane.as_root {
            title.push("  root".fg(WARN));
        }
        if pane.is_production() {
            title.push("  PROD".fg(BAD).bold());
        }
        if pane.is_loading {
            title.push(format!("  {}", ui.spinner()).fg(ACCENT));
        }
        ui.put(head, title);
        if ui.is_over(head) {
            ui.fill(head, HOVER);
        }
        ui.hit(area, act(move |app| app.files.side = side));
        ui.hit(head, act(move |app| app.choose_system(side)));
        let inner = area.inner(Margin::new(1, 1));
        let path = Rect { height: 1, ..inner };
        // The end of a path says more than its start.
        let shown = tail(if pane.path.is_empty() { "Drives" } else { &pane.path }, path.width.into());
        ui.put(path, shown.fg(if ui.is_over(path) { ACCENT } else { DIM }));
        ui.hit(
            path,
            act(move |app| {
                app.files.side = side;
                if app.files.panes[side].files.is_some() {
                    app.go_to();
                }
            }),
        );
        let list = Rect { y: inner.y + 2, height: inner.height.saturating_sub(2), ..inner };
        if let Some(error) = &pane.error {
            let mut flow = Flow::new(list, &Default::default());
            flow.text(ui, error, BAD);
            flow.line(ui, "");
            flow.buttons(ui, &[Command::new(&["r"], "Try again", move |app| app.reload_pane(side))]);
            return;
        }
        ui.wheel(area, move |app, by| {
            let pane = &mut app.files.panes[side];
            pane.cursor.step(by, pane.count());
        });
        let shift = pane.shift();
        let window = pane.cursor.window(list.height, pane.count());
        for (i, y) in window.clone().zip(list.y..) {
            let place = Rect { y, height: 1, width: list.width.saturating_sub(1), ..list };
            match i.checked_sub(shift).map(|i| &pane.entries[i]) {
                None => ui.put(place, "  ..".fg(DIM)),
                Some(entry) => draw_entry(entry, pane.marked.contains(&entry.name), ui, place),
            }
            if i == pane.cursor.at && is_here {
                ui.fill(place, SELECTED);
            } else if i == pane.cursor.at || ui.is_over(place) {
                ui.fill(place, CARD);
            }
            let choose = move |app: &mut App| {
                app.files.side = side;
                app.files.panes[side].cursor.at = i;
            };
            ui.hits.push(Hit {
                area: place,
                click: act(choose),
                double: Some(act(App::enter_entry)),
                menu: Some(act(move |app| {
                    choose(app);
                    app.show_files_menu();
                })),
            });
        }
        if pane.entries.is_empty() && !pane.is_loading && pane.files.is_some() {
            ui.put(Rect { y: list.y + shift as u16, height: 1, ..list }, "  Empty".fg(FAINT));
        }
        ui.scrollbar(list, window.start, pane.count());
        if pane.truncated {
            let last = Rect { y: area.bottom() - 1, height: 1, ..inner };
            ui.put(last, "There are more, not listed".fg(WARN));
        }
    }

    fn show_files_menu(&mut self) {
        let commands = self.files_commands();
        let name = self.files.panes[self.files.side].entry().map_or("..".into(), |e| e.name.clone());
        self.menu(name, move |_| commands.iter().map(Row::from).collect());
    }
}

impl Pane {
    fn show(&mut self, path: String, listing: Listing, name: Option<String>) {
        (self.path, self.entries, self.truncated) = (path, listing.entries, listing.truncated);
        self.marked.clear();
        let at = name.and_then(|n| self.entries.iter().position(|e| e.name == n)).map(|i| i + self.shift());
        self.cursor = Cursor::new(at.unwrap_or(0));
    }
}

fn tail(path: &str, width: usize) -> String {
    let count = path.chars().count();
    if count <= width {
        path.into()
    } else {
        format!("…{}", path.chars().skip(count + 1 - width).collect::<String>())
    }
}

fn draw_entry(entry: &FileEntry, is_marked: bool, ui: &mut Ui, area: Rect) {
    let mark = if is_marked { "✓ ".fg(ACCENT) } else { "  ".into() };
    let name = match entry.kind {
        FileKind::Dir => format!("{}/", entry.name).fg(ACCENT),
        FileKind::File => entry.name.clone().fg(TEXT),
        FileKind::Special => entry.name.clone().fg(FAINT),
    };
    let link = if entry.link { " →".fg(FAINT) } else { "".into() };
    let when = entry.modified.map(super::ago).unwrap_or_default();
    let detail = match entry.kind {
        FileKind::Dir => when,
        _ => format!("{}  {when:>12}", size(entry.size)),
    };
    let width = if area.width >= 45 { 23 } else { 0 };
    ui.put(Rect { width: area.width.saturating_sub(width), ..area }, vec![mark, name, link]);
    ui.put(Rect { x: area.right().saturating_sub(width), width, ..area }, format!("{detail:>22}").fg(FAINT));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_sizes_and_the_end_of_paths() {
        assert_eq!((size(999), size(1536), size(1023 * 1024)), ("999 B".into(), "1.5 KB".into(), "1.0 MB".into()));
        assert_eq!((tail("/var/log", 20), tail("/var/log/nginx", 7)), ("/var/log".into(), "…/nginx".into()));
    }
}
