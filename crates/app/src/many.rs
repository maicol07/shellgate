//! The page that runs one command on several connections.

use std::{collections::BTreeSet, rc::Rc};

use gpui::{
    AnyElement, AsyncApp, ClipboardItem, Context, Div, IntoElement, ParentElement, SharedString, Styled, WeakEntity,
    div, px,
};
use gpui_winui::{
    Button, CheckBox, ContentDialog, ContentDialogButton, ContentDialogResult, FontIcon, ProgressRing, ScrollViewer,
    TextBox, icons::glyphs, paint::hsla,
};
use shellgate_core::{AskError, Item, Reply, ask_all, visible};

use crate::{
    hub::{Colors, Hub, page, picture, production, two_lines},
    text,
};

/// Checkboxes to draw at most: the filter finds the others.
const SHOWN: usize = 100;

#[derive(Default)]
pub struct Many {
    line: String,
    filter: String,
    chosen: BTreeSet<String>,
    answers: Vec<Answer>,
    /// Changes at every run, so that late answers of the previous one are ignored.
    run: usize,
    pub confirming: bool,
}

struct Answer {
    item: Item,
    reply: Option<Result<Reply, SharedString>>,
}

impl Hub {
    fn chosen_items(&self) -> Vec<Item> {
        self.items.iter().filter(|i| self.many.chosen.contains(&i.id)).cloned().collect()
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

    pub fn many_page(&self, colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        let many = &self.many;
        let busy = many.answers.iter().any(|a| a.reply.is_none());
        let count = self.chosen_items().len();
        let (typed, filter) = (cx.entity(), cx.entity());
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
            .disabled(busy || count == 0 || many.line.trim().is_empty())
            .content(tr!("Run (%{count})", count = count))
            .on_click(cx.listener(|hub, _, _, cx| hub.ask_many(cx)));
        let filter = TextBox::new("many-filter")
            .text(many.filter.clone())
            .placeholder(tr!("Filter connections"))
            .accessibility_label(tr!("Filter connections"))
            .on_text_changed(move |text, _, cx| {
                let text = text.to_string();
                filter.update(cx, |hub, cx| {
                    hub.many.filter = text;
                    cx.notify();
                })
            });
        let query = many.filter.to_lowercase();
        let matches = |i: &&Item| {
            let texts = [&i.name, &i.group, &i.detail].into_iter().chain(&i.tags);
            texts.into_iter().any(|t| t.to_lowercase().contains(&query))
        };
        let usable = || self.items.iter().filter(|i| i.blocked.is_none());
        let (chosen, others): (Vec<&Item>, Vec<&Item>) =
            usable().filter(|i| many.chosen.contains(&i.id) || matches(i)).partition(|i| many.chosen.contains(&i.id));
        let hidden = others.len().saturating_sub(SHOWN);
        let rows = chosen.into_iter().chain(others.into_iter().take(SHOWN)).map(|item| {
            let (hub, id) = (cx.entity(), item.id.clone());
            let check = CheckBox::new(SharedString::from(format!("many/{id}")))
                .checked(many.chosen.contains(&id))
                .accessibility_label(item.name.clone())
                .on_change(move |_, _, cx| {
                    hub.update(cx, |hub, cx| {
                        if !hub.many.chosen.remove(&id) {
                            hub.many.chosen.insert(id.clone());
                        }
                        cx.notify();
                    })
                });
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .py(px(4.0))
                // The library makes room for a label: the icon and the name go over it, and also answer to the click.
                .child(div().w(px(20.0)).flex_none().child(check))
                .child(picture(&self.icons, item, 16.0))
                .child(two_lines(item.name.clone(), item.group.clone(), colors).flex_1())
                .children(item.production.then(|| production(colors)))
        });
        let more = (hidden > 0).then(|| {
            let text = tr!("%{count} more: write in the filter to find them.", count = hidden);
            div().text_size(px(12.0)).text_color(colors.secondary).child(text)
        });
        let list = div().flex().flex_col().pr(px(16.0)).children(rows).children(more);
        let scroll = |id: &'static str, content: Div| {
            div().flex_1().min_h(px(0.0)).child(ScrollViewer::new(id).size_full().child(content))
        };
        let answers = many.answers.iter().enumerate().map(|(i, answer)| self.answer_card(i, answer, colors));
        let answers = match many.answers.is_empty() {
            true => div()
                .text_color(colors.secondary)
                .child(tr!("Choose the connections and write a command: the answers will appear here side by side. \
                 On Linux and in containers it runs with sh, on this PC with PowerShell.")),
            false => div().flex().flex_wrap().gap(px(12.0)).children(answers),
        };
        let left = div().w(px(280.0)).flex_none().flex().flex_col().gap(px(8.0)).child(filter);
        page(tr!("Several systems"), None)
            .h_full()
            .children(self.error_bar(cx))
            .child(div().flex().gap(px(8.0)).child(div().flex_1().min_w(px(0.0)).child(line)).child(run))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .gap(px(16.0))
                    .pt(px(8.0))
                    .child(left.child(scroll("many-list", list)))
                    .child(div().flex_1().min_w(px(0.0)).flex().flex_col().child(scroll("many-answers", answers))),
            )
            .into_any_element()
    }

    fn answer_card(&self, index: usize, answer: &Answer, colors: Colors) -> Div {
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(picture(&self.icons, &answer.item, 16.0))
            .child(two_lines(answer.item.name.clone(), answer.item.group.clone(), colors).flex_1());
        let status = |text: SharedString, color| div().text_size(px(12.0)).text_color(hsla(color)).child(text);
        let text: Rc<str> = match &answer.reply {
            None => {
                header = header.child(ProgressRing::new(("many-busy", index)).size(px(16.0)));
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
        let output =
            div().h(px(height)).font_family("Cascadia Mono").text_size(px(12.0)).child(
                ScrollViewer::new(("many-text", index)).size_full().child(div().flex().flex_col().children(lines)),
            );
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
            .child(div().font_family("Cascadia Mono").text_size(px(12.0)).child(visible(&self.many.line)));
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
