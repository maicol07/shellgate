//! The side pane: details of a connection and diagnosis of its path.

use gpui::{
    AnyElement, AsyncApp, ClipboardItem, Context, IntoElement, ParentElement, SharedString, Styled, WeakEntity, div,
    prelude::*, px,
};
use gpui_winui::{
    Button, ContentDialog, ContentDialogButton, ContentDialogResult, FontIcon, InfoBar, InfoBarSeverity, ProgressRing,
    RadioButtons, ScrollViewer, icons::glyphs,
};
use shellgate_core::{Conflict, Entrance, Failure, Item, Kind, Side, Step, check, steps};

use crate::{
    form::Form,
    hub::{Colors, Hub, field, icon_button, picture, production, two_lines, used},
    live, text,
};

pub struct Diagnosis {
    steps: Vec<Step>,
    /// Steps before this one are fine.
    current: usize,
    failure: Option<Failure>,
}

impl Hub {
    pub fn side_pane(&self, colors: Colors, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (id, content, footer) = match &self.form {
            Some(form) => ("form-pane", form.render(self.error_bar(cx), cx), Some(form.buttons(cx))),
            None => {
                let selected = self.selected.as_ref()?;
                let item = self.items().iter().find(|i| &i.id == selected)?.clone();
                ("details-pane", self.details(item, colors, cx), None)
            }
        };
        let pane = div().size_full().flex().flex_col().border_l_1().border_color(colors.stroke);
        let content = div().flex_1().min_h(px(0.0)).child(ScrollViewer::new(id).size_full().child(content));
        Some(pane.child(content).children(footer))
    }

    fn details(&self, item: Item, colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        let title = two_lines(item.name.clone(), text::kind(item.kind).to_string(), colors);
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .children(
                self.icons.contains_key(&item.id).then(|| div().pr(px(8.0)).child(picture(&self.icons, &item, 32.0))),
            )
            .child(title.flex_1().text_size(px(20.0)));
        if item.editable {
            let (id, deleting) = (item.id.clone(), item.clone());
            let edit = cx.listener(move |hub, _, _, cx| {
                hub.form = hub.catalog.as_ref().and_then(|c| Form::edit(c, &id));
                cx.notify();
            });
            let delete = cx.listener(move |hub, _, _, cx| {
                hub.deleting = Some(deleting.clone());
                cx.notify();
            });
            header = header
                .child(icon_button("edit", glyphs::EDIT, tr!("Edit")).on_click(edit))
                .child(icon_button("delete", glyphs::DELETE, tr!("Delete")).on_click(delete));
        }
        let close = cx.listener(|hub, _, _, cx| hub.close_pane(cx));
        let header = header.child(icon_button("close-pane", glyphs::CANCEL, tr!("Close the details")).on_click(close));
        let mut pane = div().p(px(24.0)).flex().flex_col().gap(px(16.0)).child(header);
        if item.production {
            pane = pane.child(div().flex().child(production(colors)));
        }
        pane = pane.children(live::state(&item, colors));
        if let Some(reason) = &item.blocked {
            pane = pane.child(
                InfoBar::new("blocked")
                    .severity(InfoBarSeverity::Informational)
                    .message(text::blocked(reason))
                    .closable(false)
                    .open(true),
            );
        }
        pane = match &self.diagnosis {
            Some(diagnosis) => pane.child(diagnosis.render(colors, cx)),
            None => pane.child(gates(&item, colors)),
        };
        let blocked = item.blocked.is_some();
        let opened = item.clone();
        let open = match item.kind {
            Kind::Local => Button::new("open")
                .disabled(blocked)
                .content(tr!("Open terminal"))
                .on_click(cx.listener(move |hub, _, _, cx| hub.open(&opened, &Entrance::default(), cx)))
                .into_any_element(),
            _ => self.terminal_button(&item, cx).into_any_element(),
        };
        let files = item.files.then(|| {
            let item = item.clone();
            let browse = cx.listener(move |hub, _, _, cx| hub.show_files_of(&item, cx));
            Button::new("files").content(tr!("Files")).on_click(browse)
        });
        let log = item.logs.then(|| {
            let item = item.clone();
            let show = cx.listener(move |hub, _, _, cx| hub.show_log(&item, cx));
            Button::new("log").content(tr!("Live log")).on_click(show)
        });
        let main = div().flex().flex_wrap().gap(px(8.0)).child(open).children(files).children(log);
        pane = pane.child(main.children(self.environment_button(&item, cx)).children(self.scripts_button(&item, cx)));
        if !item.actions.is_empty() {
            pane = pane.child(self.action_buttons(&item, cx));
        }
        let column = || div().w_full().flex().flex_col().gap(px(12.0));
        let project = self.project_section(&item, colors, cx);
        let project = project.map(|p| self.fold("details/project", tr!("Project"), true, p, cx));
        let ports = self.ports_section(&item, colors, cx);
        let ports = ports.map(|p| self.fold("details/ports", tr!("Ports"), true, p, cx));
        let facts: Vec<gpui::Div> = [
            field(text::detail(item.kind), &item.detail, colors),
            field(tr!("Tags"), &item.tags.join(", "), colors),
            field(tr!("Last used"), &used(&item), colors),
            item.notes.as_ref().and_then(|n| field(tr!("Notes"), n, colors)),
        ]
        .into_iter()
        .flatten()
        .collect();
        let facts = (!facts.is_empty())
            .then(|| self.fold("details/facts", tr!("Information"), true, column().children(facts), cx));
        let running = self.diagnosis.as_ref().is_some_and(Diagnosis::is_running);
        let diagnose = Button::new("diagnose")
            .stretch(true)
            .disabled(blocked || running)
            .content(tr!("Check the path"))
            .on_click(cx.listener(|hub, _, _, cx| hub.diagnose(cx)));
        let command = format!("shellgate exec {}", item.id);
        let copy = Button::new("copy")
            .stretch(true)
            .disabled(blocked)
            .content(tr!("Copy command"))
            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(command.clone())));
        // A stretched button also fills its parent's height, so each one gets its own.
        let more = column()
            .child(div().flex_none().child(diagnose))
            .child(div().flex_none().child(copy))
            .children(self.icon_section(&item, colors, cx))
            .child(self.agents_section(&item, cx));
        let more = self.fold("details/tools", tr!("Tools"), false, more, cx);
        let folds = div().flex().flex_col().gap(px(4.0));
        pane.child(folds.children(facts).children(project).children(ports).child(more)).into_any_element()
    }

    fn diagnose(&mut self, cx: &mut Context<Self>) {
        let (Some(catalog), Some(id)) = (&self.catalog, &self.selected) else { return };
        match steps(catalog, id) {
            Ok(steps) => {
                self.diagnosis = Some(Diagnosis { steps, current: 0, failure: None });
                self.check_current(cx);
            }
            Err(error) => self.error = Some(text::blocked(&error)),
        }
        cx.notify();
    }

    /// Tests the current step, and the next ones as long as they work.
    fn check_current(&mut self, cx: &mut Context<Self>) {
        let (Some(diagnosis), Some(catalog), Some(id)) = (&mut self.diagnosis, &self.catalog, &self.selected) else {
            return;
        };
        diagnosis.failure = None;
        let Some(step) = diagnosis.steps.get(diagnosis.current).cloned() else { return };
        let (catalog, id, tested) = (catalog.clone(), id.clone(), step.clone());
        let work = cx.background_spawn(async move { check(&catalog, &id, &step) });
        let selected = self.selected.clone();
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                // The user may have moved to another connection in the meantime.
                let Some(diagnosis) = hub.diagnosis.as_mut().filter(|_| hub.selected == selected) else { return };
                if diagnosis.steps.get(diagnosis.current) != Some(&tested) {
                    return;
                }
                match result {
                    Ok(()) => {
                        diagnosis.current += 1;
                        hub.check_current(cx);
                    }
                    Err(failure) => diagnosis.failure = Some(failure),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn dialogs(&self, colors: Colors, cx: &mut Context<Self>) -> [ContentDialog; 7] {
        let hub = cx.entity();
        let name = self.deleting.as_ref().map(|i| i.name.clone()).unwrap_or_default();
        let warning = match self.deleting.as_ref().is_some_and(|i| i.production) {
            true => {
                tr!("This is a production system. The connection disappears from every device that uses the vault.")
            }
            false => tr!(
                "The connection disappears from every device that uses the vault. The remote system does not change."
            ),
        };
        let delete = ContentDialog::new("confirm-delete")
            .open(self.deleting.is_some())
            .title(tr!("Delete “%{name}”?", name = name))
            .content(warning)
            .primary_button_text(tr!("Delete"))
            .close_button_text(tr!("Cancel"))
            .default_button(ContentDialogButton::Close)
            .on_result(move |result, _, cx| {
                hub.update(cx, |hub, cx| {
                    let item = hub.deleting.take();
                    if let Some(item) = item.filter(|_| result == ContentDialogResult::Primary) {
                        hub.change(move |c| c.delete(&item.id).map(|()| None), text::edit_error, cx);
                    }
                    cx.notify();
                })
            });
        let hub = cx.entity();
        let conflicts = ContentDialog::new("conflicts")
            .open(!self.questions.is_empty() && !self.syncing)
            .title(tr!("Different changes to the same entry"))
            .content(self.conflicts(colors, cx))
            .primary_button_text(tr!("Apply"))
            .close_button_text(tr!("Later"))
            .default_button(ContentDialogButton::Primary)
            .on_result(move |result, _, cx| {
                hub.update(cx, |hub, cx| {
                    match result {
                        ContentDialogResult::Primary => hub.sync(cx),
                        _ => hub.questions.clear(),
                    }
                    cx.notify();
                })
            });
        let script = self.confirm_script(colors, cx);
        [
            delete,
            conflicts,
            script,
            self.confirm_many(cx),
            self.confirm_action(cx),
            self.confirm_cleanup(cx),
            self.files_dialog(cx),
        ]
    }

    fn conflicts(&self, colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        let list = self.questions.iter().enumerate().map(|(i, question)| {
            let hub = cx.entity();
            let shown = |value| match Conflict::shown(value) {
                None => tr!("(encrypted)"),
                Some(text) if text.is_empty() => tr!("(empty)"),
                Some(text) => text.into(),
            };
            let conflict = &question.conflict;
            div().flex().flex_col().child(format!("{}, {}", conflict.name, text::field_name(&conflict.field))).child(
                RadioButtons::new(("conflict", i))
                    .items([
                        tr!("This PC: %{value}", value = shown(conflict.local.as_ref())),
                        tr!("Remote: %{value}", value = shown(conflict.remote.as_ref())),
                    ])
                    .selected_index(Some(usize::from(question.side == Side::Remote)))
                    .on_change(move |index, _, cx| {
                        hub.update(cx, |hub, cx| {
                            if let Some(question) = hub.questions.get_mut(i) {
                                question.side = if index == 1 { Side::Remote } else { Side::Local };
                            }
                            cx.notify();
                        })
                    }),
            )
        });
        let list = div().flex().flex_col().gap(px(12.0)).text_color(colors.primary).children(list);
        let height = (88.0 * self.questions.len() as f32).min(300.0);
        div().h(px(height)).child(ScrollViewer::new("conflict-list").size_full().child(list)).into_any_element()
    }
}

impl Diagnosis {
    fn is_running(&self) -> bool {
        self.failure.is_none() && self.current < self.steps.len()
    }

    fn render(&self, colors: Colors, cx: &mut Context<Hub>) -> impl IntoElement + use<> {
        let mut list = div().flex().flex_col().gap(px(8.0));
        for (i, step) in self.steps.iter().enumerate() {
            let icon = |glyph, color| FontIcon::new(glyph).font_size(16.0).foreground(color).into_any_element();
            let mark = if i < self.current {
                icon(glyphs::COMPLETED_SOLID, colors.success)
            } else if i > self.current {
                div()
                    .size(px(10.0))
                    .m(px(3.0))
                    .rounded_full()
                    .border_1()
                    .border_color(colors.secondary)
                    .into_any_element()
            } else if self.failure.is_some() {
                icon(glyphs::STATUS_ERROR_FULL, colors.critical)
            } else {
                ProgressRing::new("checking").size(px(16.0)).into_any_element()
            };
            list = list.child(div().flex().items_center().gap(px(12.0)).child(mark).child(step.name.clone()));
        }
        let Some(failure) = &self.failure else { return list };
        let retry = Button::new("retry")
            .content(tr!("Try again from here"))
            .on_click(cx.listener(|hub, _, _, cx| hub.check_current(cx)));
        list.child(text::failure(failure))
            .children(field(tr!("Message"), &failure.detail, colors))
            .child(div().flex().child(retry))
    }
}

/// The systems crossed on the way, in order.
fn gates(item: &Item, colors: Colors) -> impl IntoElement + use<> {
    let last = item.path.len() - 1;
    div().flex().flex_col().children(
        std::iter::once(tr!("This PC")).chain(item.path.iter().map(SharedString::from)).enumerate().map(
            move |(i, name)| {
                div()
                    .flex()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .w(px(12.0))
                            .child(
                                div().size(px(10.0)).mt(px(5.0)).rounded_full().border_2().border_color(colors.primary),
                            )
                            .children((i <= last).then(|| div().w(px(1.0)).h(px(18.0)).bg(colors.secondary))),
                    )
                    .child(div().min_w(px(0.0)).truncate().child(name))
            },
        ),
    )
}
