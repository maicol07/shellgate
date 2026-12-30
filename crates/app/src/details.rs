//! The side pane: details of a connection and diagnosis of its path.

use std::time::Duration;

use gpui::{
    AnyElement, AsyncApp, ClipboardItem, Context, IntoElement, ParentElement, SharedString, Styled, WeakEntity, div,
    prelude::*, px,
};
use gpui_winui::{
    Button, ContentDialog, ContentDialogButton, ContentDialogResult, FontIcon, InfoBar, InfoBarSeverity, ProgressRing,
    RadioButtons, ScrollViewer, ToolTip, ToolTipExt,
    icons::{Glyph, glyphs},
};
use shellgate_core::{Conflict, Failure, Item, Side, Step, check, steps};

use crate::{
    form::Form,
    hub::{Colors, Hub, IconButton, field, icon_button, picture, production, two_lines, used},
    live,
    motion::appear,
    tabs::{Part, button, labelled},
    text,
};

/// How long a copy says that it was done.
const COPIED: Duration = Duration::from_secs(2);

/// What a tab can show of a system, with the id of the button.
pub fn parts(item: &Item) -> impl Iterator<Item = (&'static str, Glyph, SharedString, Part)> + use<> {
    let parts = [
        item.files.then(|| ("files", glyphs::FOLDER, tr!("Files"), Part::Files)),
        item.logs.then(|| ("log", glyphs::DOCUMENT, tr!("Live log"), Part::Log)),
        Some(("tab", glyphs::OPEN_IN_NEW_WINDOW, tr!("Open in a tab"), Part::Overview)),
    ];
    parts.into_iter().flatten()
}

pub fn exec_command(item: &Item) -> String {
    format!("shellgate exec {}", item.id)
}

pub struct Diagnosis {
    steps: Vec<Step>,
    /// Steps before this one are fine.
    current: usize,
    failure: Option<Failure>,
}

impl Hub {
    pub fn side_pane(&self, colors: Colors, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (id, content, footer) = match &self.form {
            Some(form) => {
                let content = div().child(form.render(self.error_bar(cx), cx)).child(self.form_icon(form, cx));
                ("form-pane", content.into_any_element(), Some(form.buttons(cx)))
            }
            None => {
                // The tab already shows its own.
                let selected = self.selected.as_ref().filter(|id| self.tab.as_ref() != Some(id))?;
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
        let close = cx.listener(|hub, _, _, cx| hub.close_pane(cx));
        let header = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(div().pr(px(8.0)).child(picture(&self.icons, &item, 36.0, colors)))
            .child(title.flex_1().text_size(px(20.0)))
            .child(self.edit_buttons(&item, cx))
            .child(icon_button("close-pane", glyphs::CLOSE_PANE, tr!("Close the details")).on_click(close));
        let mut pane = div().p(px(24.0)).flex().flex_col().gap(px(16.0)).child(header);
        if item.production {
            pane = pane.child(div().flex().child(production(colors)));
        }
        pane = pane.children(live::state(&item, colors)).children(self.blocked_bar(&item, cx));
        pane = pane.child(self.path(&item, colors, cx));
        let icon = |glyph| FontIcon::new(glyph).font_size(16.0).into_any_element();
        let environment = self.environment_button(&item, cx).map(|b| {
            let label = tr!("Open environment");
            let button = b.subtle().accessibility_label(label.clone()).content(icon(glyphs::LIBRARY));
            button.tool_tip("environment-tip", ToolTip::new(label))
        });
        let scripts = self.scripts_button(&item, cx).map(|b| {
            let label = tr!("Run a script");
            let button = b.accessibility_label(label.clone()).content(icon(glyphs::CODE));
            button.tool_tip("scripts-tip", ToolTip::new(label))
        });
        let row = || div().flex().flex_wrap().items_center();
        // Exactly as wide as the pane: a gap would send the last icon below.
        let open = row().child(self.terminal_button(&item, cx)).children(self.part_icons(&item, cx));
        let has_more = environment.is_some() || scripts.is_some() || !item.actions.is_empty();
        let more = has_more
            .then(|| row().gap(px(4.0)).children(scripts).children(environment).children(self.action_icons(&item, cx)));
        let buttons = div().flex().flex_col().gap(px(4.0)).child(open).children(more);
        pane = pane.child(buttons).children(self.scale_box(&item, cx));
        let project = self.project_section(&item, colors, cx);
        let project = project.map(|p| self.fold("details/project", tr!("Project"), true, p, cx));
        let ports = self.ports_section(&item, colors, cx);
        let ports = ports.map(|p| self.fold("details/ports", tr!("Ports"), true, p, cx));
        let facts = self.facts(&item, colors);
        let facts = (!facts.is_empty()).then(|| {
            let facts = div().w_full().flex().flex_col().gap(px(12.0)).children(facts);
            self.fold("details/facts", tr!("Information"), true, facts, cx)
        });
        // A stretched button also fills its parent's height, so it gets its own.
        let tools = div().w_full().flex().flex_col().gap(px(12.0));
        let tools = tools.child(self.diagnose_button(&item, cx)).child(self.tools(&item, colors, cx));
        let tools = self.fold("details/tools", tr!("Tools"), false, tools, cx);
        let folds = div().flex().flex_col().gap(px(4.0));
        pane.child(folds.children(facts).children(project).children(ports).child(tools)).into_any_element()
    }

    /// Opens a system in a tab, on what it can show.
    pub fn part_icons(&self, item: &Item, cx: &mut Context<Self>) -> Vec<IconButton> {
        let icon = parts(item).map(|(id, glyph, label, part)| {
            let item = item.clone();
            icon_button(id, glyph, label).on_click(cx.listener(move |hub, _, _, cx| hub.open_tab(&item, part, cx)))
        });
        icon.collect()
    }

    /// Says for a moment that it did it.
    pub fn copy_button(&self, id: &'static str, text: String, cx: &mut Context<Self>) -> Button {
        let is_done = self.copied.as_ref().is_some_and(|(copied, _)| *copied == id);
        let (glyph, label) =
            if is_done { (glyphs::CHECK_MARK, tr!("Copied")) } else { (glyphs::COPY, tr!("Copy command")) };
        let content = div().child(labelled(glyph, label.clone()));
        let content = appear(format!("{id}/{is_done}"), content).into_any_element();
        Button::new(id).accessibility_label(label).content(content).on_click(cx.listener(move |hub, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            let timer = cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
                cx.background_executor().timer(COPIED).await;
                let _ = hub.update(cx, |hub, cx| {
                    hub.copied = None;
                    cx.notify();
                });
            });
            // It also stops the timer of the copy before this one.
            hub.copied = Some((id, timer));
            cx.notify();
        }))
    }

    pub fn edit_item(&mut self, id: &str, cx: &mut Context<Self>) {
        self.pane.keep();
        self.form = self.catalog.as_ref().and_then(|c| Form::edit(c, id));
        cx.notify();
    }

    pub fn edit_buttons(&self, item: &Item, cx: &mut Context<Self>) -> gpui::Div {
        let (id, deleting) = (item.id.clone(), item.clone());
        let edit = cx.listener(move |hub, _, _, cx| hub.edit_item(&id, cx));
        let delete = cx.listener(move |hub, _, _, cx| {
            hub.deleting = Some(deleting.clone());
            cx.notify();
        });
        let edit = icon_button("edit", glyphs::EDIT, tr!("Edit")).on_click(edit);
        let delete = icon_button("delete", glyphs::DELETE, tr!("Delete")).on_click(delete);
        let own = [edit, delete].into_iter().filter(|_| item.editable);
        div().flex_none().flex().children(self.share_button(item, cx)).children(own)
    }

    /// Why a connection cannot be opened, and what to do when it is a choice of the user.
    pub fn blocked_bar(&self, item: &Item, cx: &mut Context<Self>) -> Option<gpui::Div> {
        item.blocked.as_ref().map(|reason| {
            let bar = InfoBar::new("blocked")
                .severity(InfoBarSeverity::Informational)
                .message(text::blocked(reason))
                .closable(false)
                .open(true);
            let choose = self.identity_button(item, cx).map(|b| div().flex().child(b));
            div().w_full().flex().flex_col().gap(px(8.0)).child(bar).children(choose)
        })
    }

    /// The way to a connection, or how its check is going.
    pub fn path(&self, item: &Item, colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        match &self.diagnosis {
            Some(diagnosis) => diagnosis.render(colors, cx).into_any_element(),
            None => gates(item, colors).into_any_element(),
        }
    }

    pub fn facts(&self, item: &Item, colors: Colors) -> Vec<gpui::Div> {
        let facts = [
            field(text::detail(item.kind), &item.detail, colors),
            field(tr!("Public IP"), item.public_ip.as_deref().unwrap_or_default(), colors),
            field(tr!("Site"), item.site.as_deref().unwrap_or_default(), colors),
            field(tr!("Tags"), &item.tags.join(", "), colors),
            field(tr!("Last used"), &used(item), colors),
            item.notes.as_ref().and_then(|n| field(tr!("Notes"), n, colors)),
        ];
        facts.into_iter().flatten().collect()
    }

    pub fn diagnose_button(&self, item: &Item, cx: &mut Context<Self>) -> gpui::Div {
        let running = self.diagnosis.as_ref().is_some_and(Diagnosis::is_running);
        let diagnose = button("diagnose", glyphs::HEALTH, tr!("Check the path"))
            .disabled(item.blocked.is_some() || running)
            .on_click(cx.listener(|hub, _, _, cx| hub.diagnose(cx)))
            .tool_tip(
                "diagnose-tip",
                ToolTip::new(tr!("Tries the systems on the way one at a time, and tells which one fails and why")),
            );
        div().flex().child(diagnose)
    }

    pub fn tools(&self, item: &Item, colors: Colors, cx: &mut Context<Self>) -> gpui::Div {
        let copy = self.copy_button("copy", exec_command(item), cx).disabled(item.blocked.is_some());
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(div().flex().child(copy))
            .children(self.icon_section(item, colors, cx))
            .child(self.agents_section(item, cx))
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

    pub fn dialogs(&self, colors: Colors, cx: &mut Context<Self>) -> [ContentDialog; 12] {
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
            self.removal_dialog(cx),
            conflicts,
            script,
            self.confirm_many(cx),
            self.confirm_bulk(cx),
            self.confirm_action(cx),
            self.confirm_cleanup(cx),
            self.files_dialog(cx),
            self.share_dialog(colors, cx),
            self.identity_dialog(colors, cx),
            self.shared_password_dialog(colors, cx),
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
                                div().size(px(10.0)).mt(px(5.0)).rounded_full().border_2().border_color(colors.accent),
                            )
                            .children((i <= last).then(|| div().w(px(1.0)).h(px(18.0)).bg(colors.accent.opacity(0.5)))),
                    )
                    .child(div().min_w(px(0.0)).truncate().child(name))
            },
        ),
    )
}
