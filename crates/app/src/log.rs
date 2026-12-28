//! A log that updates by itself, with a filter.

use std::{rc::Rc, sync::Arc, time::Duration};

use gpui::{
    AnyElement, AsyncApp, ClipboardItem, Context, IntoElement, ListHorizontalSizingBehavior, ParentElement, Styled,
    Task, UniformListScrollHandle, WeakEntity, div, prelude::*, px, relative, uniform_list,
};
use gpui_winui::{Button, ProgressRing, TextBox, icons::glyphs};
use shellgate_core::{Catalog, Item, LOG_LINES, Log};

use crate::{
    hub::{Colors, Hub, icon_button},
    text,
};

const EVERY: Duration = Duration::from_millis(150);

pub struct LogView {
    name: String,
    lines: Vec<Arc<str>>,
    filter: String,
    /// The lines that contain the filter.
    shown: Rc<Vec<Arc<str>>>,
    open: bool,
    scroll: UniformListScrollHandle,
    /// Dropping it stops the program that reads the log.
    _reader: Task<()>,
}

impl LogView {
    pub fn open(catalog: Arc<Catalog>, item: &Item, cx: &mut Context<Hub>) -> Self {
        let id = item.id.clone();
        let start = cx.background_spawn(async move { Log::follow(&catalog, &id, None) });
        let reader = cx.spawn(async move |hub: WeakEntity<Hub>, cx: &mut AsyncApp| {
            let log = match start.await {
                Ok(log) => log,
                Err(error) => {
                    let _ = hub.update(cx, |hub, cx| {
                        (hub.log, hub.error) = (None, Some(text::live_error(&error)));
                        cx.notify();
                    });
                    return;
                }
            };
            let mut seen = 0;
            loop {
                // Read before the lines, or the last ones could be lost.
                let open = log.is_open();
                let (lines, count) = log.after(seen);
                if count != seen || !open {
                    seen = count;
                    let updated = hub.update(cx, |hub, cx| {
                        if let Some(view) = &mut hub.log {
                            view.add(lines, open);
                        }
                        cx.notify();
                    });
                    if updated.is_err() || !open {
                        return;
                    }
                }
                cx.background_executor().timer(EVERY).await;
            }
        });
        Self {
            name: item.name.clone(),
            lines: Vec::new(),
            filter: String::new(),
            shown: Rc::default(),
            open: true,
            scroll: UniformListScrollHandle::new(),
            _reader: reader,
        }
    }

    fn add(&mut self, lines: Vec<Arc<str>>, open: bool) {
        // Who is reading further up must not be moved.
        let at_end = self.scroll.is_scrolled_to_end().unwrap_or(true);
        self.open = open;
        self.lines.extend(lines);
        self.lines.drain(..self.lines.len().saturating_sub(LOG_LINES));
        self.search();
        if at_end {
            self.scroll.scroll_to_bottom();
        }
    }

    fn search(&mut self) {
        let filter = self.filter.to_lowercase();
        self.shown = Rc::new(self.lines.iter().filter(|l| l.to_lowercase().contains(&filter)).cloned().collect());
    }

    pub fn render(&self, colors: Colors, cx: &mut Context<Hub>) -> AnyElement {
        let hub = cx.entity();
        let back =
            icon_button("close-log", glyphs::BACK, tr!("Back to the list")).on_click(cx.listener(|hub, _, _, cx| {
                hub.log = None;
                cx.notify();
            }));
        let status = match (self.open, self.lines.is_empty()) {
            (true, true) => div().child(ProgressRing::new("reading-log").size(px(16.0))),
            (true, false) => div().child(tr!("Lines: %{count}, live", count = self.shown.len())),
            (false, _) => div().child(tr!("Lines: %{count}, ended", count = self.shown.len())),
        };
        let filter = TextBox::new("log-filter")
            .placeholder(tr!("Show only lines that contain"))
            .accessibility_label(tr!("Filter"))
            .text(self.filter.clone())
            .on_text_changed(move |text, _, cx| {
                let text = text.to_string();
                hub.update(cx, |hub, cx| {
                    if let Some(view) = &mut hub.log {
                        view.filter = text;
                        view.search();
                        view.scroll.scroll_to_bottom();
                    }
                    cx.notify();
                })
            });
        let copied = self.shown.clone();
        let copy = Button::new("copy-log").content(tr!("Copy")).on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.join("\n")));
        });
        let shown = self.shown.clone();
        let list = uniform_list("log", shown.len(), move |range, _, _| {
            range.map(|i| div().whitespace_nowrap().px(px(12.0)).child(shown[i].to_string())).collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .size_full();
        let header = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(back)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .line_height(relative(1.4))
                    .text_size(px(20.0))
                    .child(tr!("Log of %{name}", name = self.name)),
            )
            .child(status.text_color(colors.secondary))
            .child(copy);
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(24.0))
            .child(header)
            .child(filter)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .py(px(8.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(colors.stroke)
                    .bg(colors.card)
                    .font_family("Cascadia Mono")
                    .text_size(px(12.0))
                    .child(list),
            )
            .into_any_element()
    }
}
