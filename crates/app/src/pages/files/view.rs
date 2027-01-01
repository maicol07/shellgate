//! How the panes, their questions and what is going on are drawn.

use std::rc::Rc;

use crate::ui::{
    Button, CheckBox, ContentDialog, ContentDialogButton, ContentDialogResult, FileList, FontIcon, InfoBar,
    InfoBarSeverity, ProgressBar, ProgressRing, ScrollViewer, SuggestBox, TextBox, icons::glyphs,
};
use gpui::{AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
use shellgate_core::{FileEntry, FileKind, Files, Item};

use super::{Ask, Editing, Job, Transfer};
use crate::{
    hub::Hub,
    ui,
    widgets::{Colors, icon_button, production},
};

const SUGGESTIONS: usize = 30;

impl Hub {
    pub fn files_page(&mut self, colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        let refocus = self.browser.refocus.take();
        let panes = [0, 1].map(|side| self.pane(side, refocus == Some(side), colors, cx));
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
            page = page.child(div().flex_none().h(px(height)).child(ScrollViewer::new("transfers").child(list)));
        }
        page.into_any_element()
    }

    fn pane(&self, side: usize, takes_keys: bool, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
            .child(ui::surface(colors.card, self.system_row(side, colors, cx)))
            .child(ui::surface(colors.card, self.path_row(side, cx)));
        if let Some(error) = &pane.error {
            let hub = cx.entity();
            out = out.child(
                InfoBar::new(("files-error", side)).severity(InfoBarSeverity::Error).message(error.clone()).on_close(
                    move |_, cx| {
                        hub.update(cx, |hub, cx| {
                            hub.browser.panes[side].error = None;
                            cx.notify();
                        })
                    },
                ),
            );
        }
        if pane.truncated {
            let text = tr!("There are more files, which are not shown.");
            out = out.child(div().text_size(crate::ui::SMALL).text_color(colors.secondary).child(text));
        }
        out.child(ui::surface(colors.card, self.entry_list(side, takes_keys, cx))).child(self.commands(side, cx))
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
        let system = SuggestBox::new(("system", side))
            .text(pane.query.clone().unwrap_or_else(|| pane.name.clone()))
            .accessibility_label(tr!("System"))
            .placeholder(tr!("Search connections"))
            .suggestions(labels)
            .on_text_changed(move |text, _, cx| {
                typing.update(cx, |hub, cx| {
                    hub.browser.panes[side].query = Some(text);
                    cx.notify();
                })
            })
            .on_submitted(move |(chosen, _), _, cx| {
                // Without a choice, the first one.
                if let Some(item) = known.get(chosen.unwrap_or(0)) {
                    choosing.update(cx, |hub, cx| hub.enter_system(side, item.as_ref(), cx))
                }
            });
        let mut row = div().flex().items_center().gap(px(8.0)).child(div().flex_1().min_w(px(0.0)).child(system));
        if pane.loading {
            row = row.child(ProgressRing::new(("files-loading", side)));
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
        let path = SuggestBox::new(("path", side))
            .text(pane.typed.clone())
            .accessibility_label(tr!("Path"))
            .suggestions(pane.places.iter().map(SharedString::from).collect())
            .on_text_changed(move |text, _, cx| {
                typing.update(cx, |hub, cx| {
                    hub.browser.panes[side].typed = text;
                    cx.notify();
                })
            })
            .on_submitted(move |(_, path), _, cx| going.update(cx, |hub, cx| hub.go(side, path.to_string(), cx)));
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(up)
            .child(div().flex_1().min_w(px(0.0)).child(path))
            .child(reload)
            .child(new)
    }

    fn entry_list(&self, side: usize, takes_keys: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pane = &self.browser.panes[side];
        let (select, open, drag, end, drop) = (cx.entity(), cx.entity(), cx.entity(), cx.entity(), cx.entity());
        let sort = cx.entity();
        let list = FileList {
            id: ["files-0", "files-1"][side],
            place: pane.path.clone().into(),
            entries: pane.entries.clone(),
            selected: pane.selected.clone(),
            order: pane.order,
            on_sort: Rc::new(move |order, cx| {
                sort.update(cx, |hub, cx| {
                    let pane = &mut hub.browser.panes[side];
                    pane.order = order;
                    let (entries, kept) = (pane.entries.to_vec(), pane.chosen());
                    pane.arrange(entries, &kept);
                    cx.notify();
                })
            }),
            takes_keys,
            on_select: Rc::new(move |rows, cx| {
                select.update(cx, |hub, cx| {
                    hub.browser.panes[side].selected = rows;
                    cx.notify();
                })
            }),
            on_open: Rc::new(move |row, cx| {
                open.update(cx, |hub, cx| {
                    if let Some(entry) = hub.browser.panes[side].entries.get(row).cloned() {
                        hub.open_entry(side, &entry, cx);
                    }
                })
            }),
            on_drag: Rc::new(move |rows, cx| drag.update(cx, |hub, cx| hub.drag(side, &rows, cx))),
            on_drag_end: Rc::new(move |error, cx| {
                end.update(cx, |hub, cx| {
                    hub.browser.dragged = None;
                    if error.is_some() {
                        hub.browser.panes[side].error = error;
                        cx.notify();
                    }
                })
            }),
            on_drop: Rc::new(move |(paths, into), cx| {
                drop.update(cx, |hub, cx| hub.dropped(&paths, side, into.as_deref(), cx))
            }),
        };
        div()
            .flex_1()
            .min_h(px(0.0))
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
                if let Some(picked) = hub.picked(side, &hub.browser.panes[side].selected) {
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
        .value((total > 0).then_some(done as f64 / total as f64 * 100.0))
        .accessibility_label(transfer.label.clone());
    let cancel = Button::new(("cancel-transfer", id)).content(tr!("Cancel")).on_click(move |_, _, cx| {
        let progress = progress.clone();
        // It waits for the programs to stop.
        cx.background_spawn(async move { progress.cancel() }).detach();
    });
    row.child(div().w(px(200.0)).child(bar))
        .child(div().w(px(140.0)).text_size(crate::ui::SMALL).text_color(colors.secondary).child(amount))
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
