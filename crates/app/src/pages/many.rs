//! What can be done to several connections at once, and the page that runs one command on them.

use std::{collections::BTreeSet, rc::Rc};

use crate::ui::{
    Body, Button, ContentDialog, ContentDialogButton, ContentDialogResult, FontIcon, Handler, Header, ProgressRing,
    Screen, ScrollViewer, TextBox, icons::glyphs, paint::hsla,
};
use gpui::{
    AsyncApp, ClipboardItem, Context, Div, IntoElement, ParentElement, SharedString, Styled, WeakEntity, Window, div,
    prelude::*, px,
};
use shellgate_core::{Action, AskError, Entrance, Item, Reply, ask_all, visible};

use crate::{
    hub::{Hub, Page},
    motion::enter,
    tabs::{Part, button},
    text,
    widgets::{Colors, icon_button, picture, two_lines},
};

/// More terminals than these are opened only after a question.
const TERMINALS: usize = 5;

#[derive(Default)]
pub struct Many {
    line: String,
    answers: Vec<Answer>,
    /// Changes at every run, so that late answers of the previous one are ignored.
    run: usize,
    pub confirming: bool,
    /// What to do to the marked connections, when it waits for an answer.
    bulk: Option<Bulk>,
    tag: String,
}

enum Bulk {
    Terminals,
    Act(Action),
    Tag,
    Delete,
    /// Let the AI agents see them.
    Show,
}

struct Answer {
    item: Item,
    reply: Option<Result<Reply, SharedString>>,
}

impl Hub {
    fn chosen_items(&self) -> Vec<Item> {
        self.items.iter().filter(|i| self.tree.marked.contains(&i.id)).cloned().collect()
    }

    /// Asks before touching a production system.
    fn ask_many(&mut self, cx: &mut Context<Self>) {
        match self.chosen_items().iter().any(|i| i.production) {
            true => self.many.confirming = true,
            false => self.run_many(cx),
        }
        cx.notify();
    }

    fn run_many(&mut self, cx: &mut Context<Self>) {
        let (Some(catalog), items) = (self.catalog.clone(), self.chosen_items()) else { return };
        let (ids, line) = (items.iter().map(|i| i.id.clone()).collect::<Vec<_>>(), self.many.line.clone());
        self.many.run += 1;
        let run = self.many.run;
        self.many.answers = items.into_iter().map(|item| Answer { item, reply: None }).collect();
        let (sender, receiver) = async_channel::unbounded::<(usize, Result<Reply, AskError>)>();
        // It waits for the slowest system, and must not hold one of the threads of the interface.
        std::thread::spawn(move || {
            ask_all(&catalog, &ids, &line, |index, reply| {
                // Nobody listens after the window closes.
                let _ = sender.send_blocking((index, reply));
            });
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Ok((index, reply)) = receiver.recv().await {
                let updated = hub.update(cx, |hub, cx| {
                    if hub.many.run == run {
                        hub.many.answers[index].reply = Some(reply.map_err(|e| text::ask_error(&e)));
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn many_page(&self, colors: Colors, cx: &mut Context<Self>) -> Screen {
        let many = &self.many;
        let busy = many.answers.iter().any(|a| a.reply.is_none());
        let chosen = self.chosen_items();
        let typed = cx.entity();
        let line = TextBox::new("many-line")
            .text(many.line.clone())
            .placeholder(tr!("Command, such as: df -h /"))
            .accessibility_label(tr!("Command"))
            .on_text_changed(move |text, _, cx| {
                let text = text.to_string();
                typed.update(cx, |hub, cx| {
                    hub.many.line = text;
                    cx.notify();
                })
            });
        let run = Button::new("many-run")
            .accent()
            .disabled(busy || chosen.is_empty() || many.line.trim().is_empty())
            .content(tr!("Run (%{count})", count = chosen.len()))
            .on_click(cx.listener(|hub, _, _, cx| hub.ask_many(cx)));
        let hub = cx.entity();
        let back: Handler<()> = Rc::new(move |(), _, cx| {
            hub.update(cx, |hub, cx| {
                hub.page = Page::List;
                cx.notify();
            })
        });
        let names = chosen.iter().map(|item| {
            let chip = div().flex().items_center().gap(px(6.0)).px(px(8.0)).py(px(4.0)).rounded(px(4.0));
            let chip = chip.bg(colors.card).border_1().border_color(colors.stroke);
            chip.child(picture(&self.icons, item, 16.0, colors)).child(item.name.clone())
        });
        let answers = many.answers.iter().enumerate().map(|(i, answer)| self.answer_card(i, answer, colors));
        let answers = match many.answers.is_empty() {
            true => div()
                .text_color(colors.secondary)
                .child(tr!("Write a command: the answers will appear here side by side. \
                 On Linux and in containers it runs with sh, on this PC with PowerShell.")),
            false => div().flex().flex_wrap().gap(px(12.0)).children(answers),
        };
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .px(px(24.0))
            .pb(px(24.0))
            .children(self.error_bar(cx))
            .child(div().flex().flex_wrap().gap(px(6.0)).children(names))
            .child(div().flex().gap(px(8.0)).child(div().flex_1().min_w(px(0.0)).child(line)).child(run))
            .child(div().flex_1().min_h(px(0.0)).child(ScrollViewer::new("many-answers").child(answers)));
        let header = Header {
            on_back: Some((tr!("Back to the list"), back)),
            title: tr!("Run a command"),
            ..Default::default()
        };
        Screen {
            id: "many".into(),
            header: Some(header),
            search: None,
            scopes: None,
            body: Body::Whole(content.into_any_element()),
        }
    }

    /// What can be done to the marked connections, over the bottom of the list.
    pub fn bulk_bar(&self, colors: Colors, cx: &mut Context<Self>) -> Option<Div> {
        let items = self.chosen_items();
        if items.is_empty() {
            return None;
        }
        let ask = |bulk: fn() -> Bulk| {
            cx.listener(move |hub: &mut Self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                hub.ask_bulk(bulk(), cx)
            })
        };
        let bar_button = |id, icon, label| button(id, icon, label).subtle();
        let mut bar = div().flex().flex_wrap().items_center().gap(px(4.0));
        if items.iter().any(|i| i.blocked.is_none()) {
            let run = cx.listener(|hub, _, _, cx| {
                hub.enter_tab(None, None, cx);
                (hub.page, hub.many.answers) = (Page::Many, Vec::new());
                cx.notify();
            });
            bar = bar.child(bar_button("bulk-run", glyphs::PLAY, tr!("Run a command")).on_click(run)).child(
                bar_button("bulk-terminals", glyphs::COMMAND_PROMPT, tr!("Terminals"))
                    .on_click(ask(|| Bulk::Terminals)),
            );
        }
        let tabs = cx.listener(|hub, _, _, cx| {
            for item in hub.chosen_items() {
                hub.open_tab(&item, Part::Overview, cx);
            }
            hub.tree.marked.clear();
        });
        bar = bar.child(bar_button("bulk-tabs", glyphs::OPEN_IN_NEW_WINDOW, tr!("Open in tabs")).on_click(tabs));
        for (action, id, icon) in [
            (Action::Start, "bulk-start", glyphs::POWER_BUTTON),
            (Action::Stop, "bulk-stop", glyphs::STOP),
            (Action::Restart, "bulk-restart", glyphs::REFRESH),
        ] {
            if items.iter().any(|i| i.actions.contains(&action)) {
                let act = bar_button(id, icon, text::action(action)).disabled(self.acting.is_some());
                bar = bar.child(act.on_click(cx.listener(move |hub, _, _, cx| hub.ask_bulk(Bulk::Act(action), cx))));
            }
        }
        let sources: BTreeSet<String> = items.iter().filter_map(|i| i.source.clone()).collect();
        if !sources.is_empty() {
            let sources: Vec<String> = sources.into_iter().collect();
            let refresh =
                bar_button("bulk-refresh", glyphs::SYNC, tr!("Refresh")).disabled(self.is_refreshing(&sources));
            bar = bar.child(refresh.on_click(cx.listener(move |hub, _, _, cx| hub.refresh(sources.clone(), cx))));
        }
        if items.iter().any(|i| i.editable) {
            bar = bar
                .child(bar_button("bulk-tag", glyphs::TAG, tr!("Tag")).on_click(ask(|| Bulk::Tag)))
                .child(bar_button("bulk-delete", glyphs::DELETE, tr!("Delete")).on_click(ask(|| Bulk::Delete)));
        }
        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        let hidden = ids.iter().any(|id| !self.agents.is_allowed(id));
        let label = if hidden { tr!("Show to AI agents") } else { tr!("Hide from AI agents") };
        let agents = bar_button("bulk-agents", glyphs::ROBOT, label);
        bar = bar.child(agents.on_click(cx.listener(move |hub, _, _, cx| match hidden {
            true => hub.ask_bulk(Bulk::Show, cx),
            false => hub.allow_agents(&ids, false, cx),
        })));
        let all = icon_button("bulk-all", glyphs::MULTI_SELECT, tr!("Select all"));
        let none = icon_button("bulk-none", glyphs::CANCEL, tr!("Clear the selection"));
        let count = div().px(px(8.0)).text_color(colors.accent).child(tr!("Selected: %{count}", count = items.len()));
        let frame = div()
            .occlude()
            .max_w_full()
            .flex()
            .items_center()
            .p(px(6.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(colors.accent.opacity(0.4))
            .bg(colors.solid)
            .shadow_lg()
            .child(count.flex_none())
            .child(bar.flex_1())
            .child(all.on_click(cx.listener(|hub, _, _, cx| hub.mark_all(cx))))
            .child(none.on_click(cx.listener(|hub, _, _, cx| {
                hub.tree.marked.clear();
                cx.notify();
            })));
        let place = div().absolute().bottom(px(16.0)).left(px(16.0)).right(px(16.0));
        Some(place.flex().justify_center().child(enter("bulk", frame)))
    }

    /// Asks first, unless it is never a surprise.
    fn ask_bulk(&mut self, bulk: Bulk, cx: &mut Context<Self>) {
        let items = self.chosen_items();
        let ask = match &bulk {
            Bulk::Terminals => items.iter().filter(|i| i.blocked.is_none()).count() > TERMINALS,
            Bulk::Act(action) => *action == Action::Stop || (action.interrupts() && items.iter().any(|i| i.production)),
            Bulk::Tag | Bulk::Delete | Bulk::Show => true,
        };
        self.many.tag.clear();
        match ask {
            true => self.many.bulk = Some(bulk),
            false => self.do_bulk(bulk, cx),
        }
        cx.notify();
    }

    fn do_bulk(&mut self, bulk: Bulk, cx: &mut Context<Self>) {
        let items = self.chosen_items();
        let editable: Vec<String> = items.iter().filter(|i| i.editable).map(|i| i.id.clone()).collect();
        match bulk {
            Bulk::Terminals => {
                for item in items.iter().filter(|i| i.blocked.is_none()) {
                    self.launch(item, &Entrance::default(), cx);
                }
            }
            Bulk::Act(action) => self.act_on(items, action, cx),
            Bulk::Tag => {
                let tag = self.many.tag.trim().to_string();
                self.change(move |c| c.toggle_tag(&editable, &tag).map(|()| None), text::edit_error, cx);
            }
            Bulk::Delete => self.change(move |c| c.delete_all(&editable).map(|()| None), text::edit_error, cx),
            Bulk::Show => self.allow_agents(&items.into_iter().map(|i| i.id).collect::<Vec<_>>(), true, cx),
        }
        cx.notify();
    }

    pub fn confirm_bulk(&self, cx: &mut Context<Self>) -> ContentDialog {
        let items = self.chosen_items();
        let concerned = |i: &&Item| match &self.many.bulk {
            Some(Bulk::Terminals) => i.blocked.is_none(),
            Some(Bulk::Act(action)) => i.actions.contains(action),
            Some(Bulk::Tag | Bulk::Delete) => i.editable,
            Some(Bulk::Show) => !self.agents.is_allowed(&i.id),
            None => false,
        };
        let items: Vec<&Item> = items.iter().filter(concerned).collect();
        let (title, label) = match &self.many.bulk {
            Some(Bulk::Terminals) => (tr!("Open %{count} terminals?", count = items.len()), tr!("Open")),
            Some(Bulk::Act(action)) => {
                let label = text::action(*action);
                (tr!("%{action}: %{count} connections?", action = label, count = items.len()), label)
            }
            Some(Bulk::Tag) => (tr!("Tag %{count} connections", count = items.len()), tr!("Apply")),
            Some(Bulk::Delete) => (tr!("Delete %{count} connections?", count = items.len()), tr!("Delete")),
            Some(Bulk::Show) => (tr!("Show %{count} connections to AI agents?", count = items.len()), tr!("Show")),
            None => Default::default(),
        };
        let names = |items: Vec<&&Item>| items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(", ");
        let production = names(items.iter().filter(|i| i.production).collect());
        let mut content = div().flex().flex_col().gap(px(12.0)).child(names(items.iter().collect()));
        if !production.is_empty() && !matches!(self.many.bulk, Some(Bulk::Terminals | Bulk::Tag)) {
            content = content.child(tr!("Production systems: %{names}.", names = production));
        }
        if matches!(self.many.bulk, Some(Bulk::Delete)) {
            content =
                content.child(tr!("They disappear from every device that uses the vault. The systems do not change."));
        }
        let is_tag = matches!(self.many.bulk, Some(Bulk::Tag));
        if is_tag {
            let hub = cx.entity();
            let tag = TextBox::new("bulk-tag-name")
                .text(self.many.tag.clone())
                .placeholder(tr!("Tag"))
                .accessibility_label(tr!("Tag"))
                .on_text_changed(move |text, _, cx| {
                    let text = text.to_string();
                    hub.update(cx, |hub, cx| {
                        hub.many.tag = text;
                        cx.notify();
                    })
                });
            content = content.child(tag).child(tr!("If all of them already have it, it is removed."));
        }
        let hub = cx.entity();
        let default = if is_tag { ContentDialogButton::Primary } else { ContentDialogButton::Close };
        ContentDialog::new("confirm-bulk")
            .open(self.many.bulk.is_some())
            .title(title)
            .content(content.into_any_element())
            .primary_button_text(label)
            .primary_button_enabled(!is_tag || !self.many.tag.trim().is_empty())
            .close_button_text(tr!("Cancel"))
            .default_button(default)
            .on_result(move |result, _, cx| {
                hub.update(cx, |hub, cx| {
                    let bulk = hub.many.bulk.take();
                    if let Some(bulk) = bulk.filter(|_| result == ContentDialogResult::Primary) {
                        hub.do_bulk(bulk, cx);
                    }
                    cx.notify();
                })
            })
    }

    fn answer_card(&self, index: usize, answer: &Answer, colors: Colors) -> Div {
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(picture(&self.icons, &answer.item, 24.0, colors))
            .child(two_lines(answer.item.name.clone(), answer.item.group.clone(), colors).flex_1());
        let status = |text: SharedString, color| div().text_size(crate::ui::SMALL).text_color(hsla(color)).child(text);
        let text: Rc<str> = match &answer.reply {
            None => {
                header = header.child(ProgressRing::new(("many-busy", index)));
                "".into()
            }
            Some(Ok(Reply { code, text })) => {
                header = header.child(match code {
                    Some(0) => status(tr!("Done"), colors.success),
                    Some(code) => status(tr!("Code %{code}", code = code), colors.critical),
                    None => status(tr!("Stopped"), colors.critical),
                });
                visible(text.trim_end()).into()
            }
            Some(Err(error)) => {
                header = header.child(status(tr!("Failed"), colors.critical));
                error.as_ref().into()
            }
        };
        let copied = text.clone();
        let copy = Button::new(("many-copy", index))
            .subtle()
            .accessibility_label(tr!("Copy the answer of %{name}", name = answer.item.name))
            .content(FontIcon::new(glyphs::COPY).font_size(16.0).into_any_element())
            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.to_string())));
        let header = header.children((!text.is_empty()).then_some(copy));
        let lines = text.lines().map(|l| div().min_h(px(16.0)).child(l.to_string())).collect::<Vec<_>>();
        // Roughly: the longest lines wrap, and the rest scrolls.
        let rows: usize = text.lines().map(|l| 1 + l.chars().count() / 40).sum();
        let height = (18.0 * rows as f32 + 8.0).clamp(26.0, 280.0);
        let output = div()
            .h(px(height))
            .font_family(crate::ui::MONO)
            .text_size(crate::ui::SMALL)
            .child(ScrollViewer::new(("many-text", index)).child(div().flex().flex_col().children(lines)));
        div()
            .flex_1()
            .min_w(px(300.0))
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(colors.stroke)
            .bg(colors.card)
            .child(header)
            .child(output)
    }

    pub fn confirm_many(&self, cx: &mut Context<Self>) -> ContentDialog {
        let hub = cx.entity();
        let names: Vec<String> = self.chosen_items().into_iter().filter(|i| i.production).map(|i| i.name).collect();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(tr!("Production systems: %{names}.", names = names.join(", ")))
            .child(div().font_family(crate::ui::MONO).text_size(crate::ui::SMALL).child(visible(&self.many.line)));
        ContentDialog::new("confirm-many")
            .open(self.many.confirming)
            .title(tr!("Run the command in production too?"))
            .content(content.into_any_element())
            .primary_button_text(tr!("Run"))
            .close_button_text(tr!("Cancel"))
            .default_button(ContentDialogButton::Close)
            .on_result(move |result, _, cx| {
                hub.update(cx, |hub, cx| {
                    hub.many.confirming = false;
                    if result == ContentDialogResult::Primary {
                        hub.run_many(cx);
                    }
                    cx.notify();
                })
            })
    }
}
