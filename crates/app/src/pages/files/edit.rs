//! The files of other systems open in an editor of this PC.

use std::{path::PathBuf, sync::Arc, time::Duration};

use gpui::{AppContext, AsyncApp, Context, WeakEntity};
use shellgate_core::{Edit, Files, FilesError, editors};

use super::{Ask, Editing};
use crate::{hub::Hub, text};

/// How often the files open in an editor are looked at.
const WATCH: Duration = Duration::from_secs(1);

impl Hub {
    pub(super) fn edit(&mut self, side: usize, files: Arc<Files>, path: String, cx: &mut Context<Self>) {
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

    pub(super) fn send(&mut self, id: usize, force: bool, cx: &mut Context<Self>) {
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
}
